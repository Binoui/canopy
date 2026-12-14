#pragma once

#include "include/base/cef_bind.h"
#include "include/cef_parser.h"
#include "include/cef_resource_request_handler.h"
#include "include/cef_thread.h"
#include "include/wrapper/cef_closure_task.h"

#include <atomic>
#include <cerrno>
#include <chrono>
#include <fcntl.h>
#include <map>
#include <poll.h>
#include <string>
#include <string_view>
#include <sys/socket.h>
#include <unistd.h>

class Blocker final : public CefBaseRefCounted {
    using Clock = std::chrono::steady_clock;
    static constexpr int socket = 3;
    static constexpr size_t max_query = 64 * 1024;
    static constexpr size_t max_pending = 256;

    const CefRefPtr<CefThread> worker_;
    const CefRefPtr<CefTaskRunner> runner_;
    std::atomic_bool connected_{true};
    size_t pending_ = 0;
    bool awaiting_reply_ = false;
    std::map<int, std::string> loading_origins_;

    explicit Blocker(CefRefPtr<CefThread> worker) : worker_(worker), runner_(worker->GetTaskRunner()) {}

    static constexpr std::string_view destination(cef_resource_type_t type) {
        switch (type) {
        case RT_SUB_FRAME:
        case RT_NAVIGATION_PRELOAD_SUB_FRAME:
            return "iframe";
        case RT_STYLESHEET:
            return "style";
        case RT_SCRIPT:
        case RT_WORKER:
        case RT_SHARED_WORKER:
        case RT_SERVICE_WORKER:
            return "script";
        case RT_IMAGE:
        case RT_FAVICON:
            return "image";
        case RT_FONT_RESOURCE:
            return "font";
        case RT_OBJECT:
        case RT_PLUGIN_RESOURCE:
            return "object";
        case RT_MEDIA:
            return "video";
        case RT_XHR:
        case RT_PING:
            return "empty";
        default:
            return "";
        }
    }

    static bool web(std::string_view url) {
        return url.starts_with("https://") || url.starts_with("http://");
    }

    static std::string origin(const CefString &url) {
        CefURLParts parts;
        return CefParseURL(url, parts) ? CefString(&parts.origin).ToString() : "";
    }

    void finish(CefRefPtr<CefCallback> callback, bool block) {
        --pending_;
        if (block)
            callback->Cancel();
        else
            callback->Continue();
    }

    void disconnect() {
        connected_ = false;
        shutdown(socket, SHUT_RDWR);
    }

    bool read_reply(Clock::time_point deadline) {
        using namespace std::chrono;
        pollfd reply{socket, POLLIN, 0};
        while (connected_) {
            const auto remaining = ceil<milliseconds>(deadline - Clock::now()).count();
            if (remaining <= 0)
                break;
            const int ready = poll(&reply, 1, remaining);
            if (ready == 0)
                break;
            if (ready < 0 && errno == EINTR)
                continue;
            unsigned char verdict;
            if (ready < 0 || recv(socket, &verdict, 1, MSG_DONTWAIT) != 1 || verdict > 1) {
                disconnect();
                break;
            }
            awaiting_reply_ = false;
            return verdict == 1;
        }
        return false;
    }

    bool should_block(const std::string &query, Clock::time_point deadline) {
        if (awaiting_reply_)
            read_reply(deadline);
        if (!connected_ || awaiting_reply_ || Clock::now() >= deadline)
            return false;
        if (send(socket, query.data(), query.size(), MSG_NOSIGNAL | MSG_DONTWAIT) != ssize_t(query.size())) {
            disconnect();
            return false;
        }
        awaiting_reply_ = true;
        return read_reply(deadline);
    }

    void check(std::string query, Clock::time_point deadline, CefRefPtr<CefCallback> callback) {
        const bool block = should_block(query, deadline);
        CefPostTask(TID_IO, base::BindOnce(&Blocker::finish, CefRefPtr<Blocker>(this), callback, block));
    }

    class Resource final : public CefResourceRequestHandler {
        const CefRefPtr<Blocker> blocker_;
        const std::string top_;

      public:
        Resource(CefRefPtr<Blocker> blocker, std::string top) : blocker_(blocker), top_(std::move(top)) {}

        ReturnValue OnBeforeResourceLoad(CefRefPtr<CefBrowser>, CefRefPtr<CefFrame>,
                                         CefRefPtr<CefRequest> request,
                                         CefRefPtr<CefCallback> callback) override {
            return blocker_->queue(top_, request, callback);
        }

      private:
        IMPLEMENT_REFCOUNTING(Resource);
    };

    cef_return_value_t queue(const std::string &top, CefRefPtr<CefRequest> request,
                             CefRefPtr<CefCallback> callback) {
        if (!connected_ || pending_ >= max_pending)
            return RV_CONTINUE;
        const auto url = request->GetURL().ToString();
        const auto method = request->GetMethod().ToString();
        const auto dest = destination(request->GetResourceType());
        if (!web(url) || top.size() + url.size() + method.size() + dest.size() + 4 > max_query ||
            top.find_first_of("\t\r\n") != std::string::npos ||
            url.find_first_of("\t\r\n") != std::string::npos ||
            method.find_first_of("\t\r\n") != std::string::npos)
            return RV_CONTINUE;
        auto query = top + '\t' + url + '\t' + method + '\t';
        query.append(dest).push_back('\n');
        auto task = base::BindOnce(&Blocker::check, CefRefPtr<Blocker>(this), std::move(query),
                                   Clock::now() + std::chrono::seconds(1), callback);
        if (!runner_->PostTask(CefCreateClosureTask(std::move(task))))
            return RV_CONTINUE;
        ++pending_;
        return RV_CONTINUE_ASYNC;
    }

  public:
    static bool inherit() {
        sockaddr_storage peer;
        socklen_t size = sizeof peer;
        return fcntl(socket, F_GETFD) == 0 && fcntl(socket, F_SETFD, FD_CLOEXEC) == 0 &&
               getpeername(socket, reinterpret_cast<sockaddr *>(&peer), &size) == 0 &&
               peer.ss_family == AF_UNIX;
    }

    static CefRefPtr<Blocker> start() {
        auto worker = CefThread::CreateThread("Request filter");
        if (worker)
            return new Blocker(worker);
        close(socket);
        return nullptr;
    }

    void stop() {
        disconnect();
        worker_->Stop();
        close(socket);
    }

    CefRefPtr<CefResourceRequestHandler> handler(CefRefPtr<CefBrowser> browser, CefRefPtr<CefFrame> frame,
                                                 CefRefPtr<CefRequest> request, const CefString &initiator) {
        if (!connected_ || !browser)
            return nullptr;
        const auto type = request->GetResourceType();
        if (type == RT_MAIN_FRAME || type == RT_NAVIGATION_PRELOAD_MAIN_FRAME) {
            // The previous document can still be the main frame during an early preload.
            loading_origins_[browser->GetIdentifier()] = origin(request->GetURL());
            return nullptr;
        }
        // The old page can still issue requests while its replacement loads.
        const bool initiator_is_top =
            frame && frame->IsMain() && type != RT_SUB_FRAME && type != RT_NAVIGATION_PRELOAD_SUB_FRAME;
        auto top = initiator_is_top ? initiator.ToString() : "";
        if (!web(top)) {
            auto main = browser->GetMainFrame();
            top = main ? origin(main->GetURL()) : "";
            auto loading = loading_origins_.find(browser->GetIdentifier());
            if (loading != loading_origins_.end() && !loading->second.empty() && (initiator_is_top || !web(top)))
                top = loading->second;
        }
        return web(top) ? new Resource(this, std::move(top)) : nullptr;
    }

    void clear_loading_origin(int browser) { loading_origins_.erase(browser); }

  private:
    IMPLEMENT_REFCOUNTING(Blocker);
};
