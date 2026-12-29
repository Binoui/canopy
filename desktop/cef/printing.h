#pragma once

#include "navigation.h"

#include <chrono>
#include <cstring>
#include <fcntl.h>
#include <functional>
#include <sys/socket.h>
#include <sys/stat.h>
#include <unistd.h>

class Printing final : public CefBaseRefCounted {
    static constexpr int settle_ms = 10000;
    static constexpr auto request_lifetime = std::chrono::seconds(5);

    static constexpr int socket = 7;
    static inline bool connected = false;

    class Job final : public CefPrintHandler, public CefDevToolsMessageObserver {
        enum class State { Preparing, Choosing, Rendering, Ended };

      public:
        explicit Job(CefRefPtr<Printing> owner)
            : owner_(owner), revision_(owner->revision_), document_(owner->document()) {}

        bool Current() const {
            return document_ && revision_ == owner_->revision_ && document_ == owner_->document();
        }

        void OnPrintStart(CefRefPtr<CefBrowser>) override {
            if (Current()) {
                owner_->waiting_document_ = 0;
                owner_->requested_ = std::chrono::steady_clock::now();
            }
        }

        void OnPrintSettings(CefRefPtr<CefBrowser>, CefRefPtr<CefPrintSettings> settings, bool defaults) override {
            if (!defaults)
                return;
            settings->SetDPI(300);
            settings->SetPrinterPrintableArea({2480, 3508}, {0, 0, 2480, 3508}, true);
        }

        bool OnPrintDialog(CefRefPtr<CefBrowser>, bool selection, CefRefPtr<CefPrintDialogCallback> callback) override {
            if (state_ != State::Preparing || !connected || owner_->active() || !Current())
                return false;
            owner_->reset_before_print_ = false;
            owner_->requested_ = {};
            static int next_id = 0;
            id_ = ++next_id;
            state_ = State::Choosing;
            has_selection_ = selection;
            callback_ = callback;
            owner_->job_ = this;
            CefPostDelayedTask(TID_UI, base::BindOnce(&Printing::Timeout, owner_, id_), 330000);
            auto event = CefDictionaryValue::Create();
            event->SetString("event", "print");
            event->SetInt("document", document_);
            event->SetInt("id", id_);
            event->SetBool("selection", selection);
            SendEvent(event);
            return true;
        }

        bool OnPrintJob(CefRefPtr<CefBrowser>, const CefString &, const CefString &pdf,
                        CefRefPtr<CefPrintJobCallback> callback) override {
            if (state_ != State::Rendering)
                return false;
            CefRefPtr<Job> keep(this);
            if (!Current()) {
                End(false);
            } else if (!transfer(pdf)) {
                End(true);
            } else {
                state_ = State::Ended;
                registration_ = nullptr;
                owner_->finished(this);
                auto event = CefDictionaryValue::Create();
                event->SetString("event", "printfile");
                event->SetInt("document", document_);
                event->SetInt("id", id_);
                SendEvent(event);
            }
            callback->Continue();
            return true;
        }

        void OnPrintReset(CefRefPtr<CefBrowser>) override {
            if (state_ == State::Preparing && revision_ == owner_->revision_)
                owner_->requested_ = {};
            Cancel(state_ == State::Rendering);
        }

        bool choosing() const { return state_ == State::Choosing; }

        void Cancel(bool failed = false, CefRefPtr<CefBrowser> original = nullptr) {
            if (!choosing() && state_ != State::Rendering)
                return;
            CefRefPtr<Job> keep(this);
            const bool stop = state_ == State::Rendering && original && Current() && original->IsValid() &&
                              !original->IsLoading();
            if (state_ == State::Rendering)
                owner_->reset_before_print_ = !stop || !settling_;
            End(failed);
            if (auto callback = std::exchange(callback_, nullptr))
                callback->Cancel();
            else if (stop)
                original->StopLoad();
        }

        void Timeout(int id) {
            if (id == id_)
                Cancel(true);
        }

        void OnDevToolsMethodResult(CefRefPtr<CefBrowser> browser, int method, bool, const void *, size_t) override {
            if (state_ == State::Rendering && method == method_)
                Settle(browser);
        }

        void Settle(CefRefPtr<CefBrowser> browser) {
            if (std::exchange(settling_, true))
                return;
            registration_ = nullptr;
            CefPostDelayedTask(TID_UI, base::BindOnce(&Job::Expire, CefRefPtr<Job>(this), browser), settle_ms);
        }

        void Expire(CefRefPtr<CefBrowser> browser) {
            if (state_ == State::Rendering)
                Cancel(true, browser);
        }

        void Reply(CefRefPtr<CefBrowser> browser, int document, int id, std::string_view input) {
            if (document != document_ || id != id_)
                return;
            if (input == "cancel" || !Current())
                return Cancel(false, browser);
            if (!choosing())
                return;
            auto settings = Settings(input);
            if (!settings)
                return Cancel();
            CefRefPtr<Job> keep(this);
            state_ = State::Rendering;
            std::exchange(callback_, nullptr)->Continue(settings);
            if (state_ != State::Rendering || !browser->IsValid())
                return;
            auto host = browser->GetHost();
            registration_ = host->AddDevToolsMessageObserver(this);
            auto params = CefDictionaryValue::Create();
            params->SetString("expression", "0");
            method_ = host->ExecuteDevToolsMethod(0, "Runtime.evaluate", params);
            if (!method_)
                Settle(browser);
        }

      private:
        CefRefPtr<CefPrintSettings> Settings(std::string_view input) const {
            const auto value = CefParseJSON(input.data(), input.size(), JSON_PARSER_RFC);
            const auto reply = value ? value->GetDictionary() : nullptr;
            const auto paper = reply ? reply->GetList("paper") : nullptr;
            const auto area = reply ? reply->GetList("area") : nullptr;
            const auto pages = reply ? reply->GetList("pages") : nullptr;
            int box[6];
            if (!paper || !area || !pages || paper->GetSize() != 2 || area->GetSize() != 4 ||
                pages->GetSize() > 1024 || reply->GetType("dpi") != VTYPE_INT ||
                reply->GetType("selection") != VTYPE_BOOL || reply->GetType("landscape") != VTYPE_BOOL)
                return nullptr;
            const auto dpi = reply->GetInt("dpi");
            if (dpi < 72 || dpi > 9600)
                return nullptr;
            const int max_edge = 200 * dpi;
            for (size_t i = 0; i < 6; ++i) {
                const auto &list = i < 2 ? paper : area;
                const size_t at = i < 2 ? i : i - 2;
                if (list->GetType(at) != VTYPE_INT)
                    return nullptr;
                box[i] = list->GetInt(at);
            }
            const auto [width, height, x, y, w, h] = box;
            if (width <= 0 || width > max_edge || height <= 0 || height > max_edge || x < 0 || y < 0 || w <= 0 ||
                h <= 0 || x > width - w || y > height - h)
                return nullptr;
            std::vector<CefRange> ranges;
            for (size_t i = 0; i < pages->GetSize(); ++i) {
                const auto range = pages->GetList(i);
                if (!range || range->GetSize() != 2 || range->GetType(0) != VTYPE_INT ||
                    range->GetType(1) != VTYPE_INT || range->GetInt(0) < 0 || range->GetInt(1) < range->GetInt(0) ||
                    range->GetInt(1) >= 100000)
                    return nullptr;
                ranges.emplace_back(range->GetInt(0), range->GetInt(1));
            }
            const bool selection = reply->GetBool("selection");
            if (selection && (!has_selection_ || !ranges.empty()))
                return nullptr;
            auto settings = CefPrintSettings::Create();
            settings->SetDPI(dpi);
            settings->SetOrientation(reply->GetBool("landscape"));
            settings->SetPrinterPrintableArea({width, height}, {x, y, w, h}, false);
            settings->SetPageRanges(ranges);
            settings->SetSelectionOnly(selection);
            settings->SetColorModel(COLOR_MODEL_COLOR);
            settings->SetCopies(1);
            return settings;
        }

        bool transfer(const CefString &path) const {
            const auto name = path.ToString();
            int file = open(name.c_str(), O_RDONLY | O_CLOEXEC | O_NONBLOCK | O_NOFOLLOW);
            if (file < 0)
                return false;
            int packet[] = {document_, id_};
            iovec data{packet, sizeof packet};
            alignas(cmsghdr) char control[CMSG_SPACE(sizeof file)]{};
            msghdr message{};
            message.msg_iov = &data;
            message.msg_iovlen = 1;
            message.msg_control = control;
            message.msg_controllen = sizeof control;
            auto rights = CMSG_FIRSTHDR(&message);
            rights->cmsg_level = SOL_SOCKET;
            rights->cmsg_type = SCM_RIGHTS;
            rights->cmsg_len = CMSG_LEN(sizeof file);
            memcpy(CMSG_DATA(rights), &file, sizeof file);
            struct stat info{};
            char magic[5];
            bool sent = unlink(name.c_str()) == 0 && fstat(file, &info) == 0 && S_ISREG(info.st_mode) &&
                        !info.st_nlink && info.st_size >= 5 && info.st_size <= (512 << 20) &&
                        pread(file, magic, sizeof magic, 0) == sizeof magic && !memcmp(magic, "%PDF-", sizeof magic) &&
                        sendmsg(socket, &message, MSG_NOSIGNAL | MSG_DONTWAIT) == sizeof packet;
            close(file);
            return sent;
        }

        void End(bool failed) {
            state_ = State::Ended;
            registration_ = nullptr;
            owner_->finished(this);
            auto event = CefDictionaryValue::Create();
            event->SetString("event", "printend");
            event->SetInt("id", id_);
            event->SetInt("document", document_);
            event->SetBool("failed", failed);
            SendEvent(event);
        }

        const CefRefPtr<Printing> owner_;
        CefRefPtr<CefPrintDialogCallback> callback_;
        CefRefPtr<CefRegistration> registration_;
        State state_ = State::Preparing;
        const uint64_t revision_;
        const int document_;
        int id_ = 0, method_ = 0;
        bool has_selection_ = false, settling_ = false;
        IMPLEMENT_REFCOUNTING(Job);
    };

    int document() const { return allow ? allow() : 0; }

    void Timeout(int id) {
        if (auto job = job_)
            job->Timeout(id);
    }

    void finished(Job *job) {
        if (job_ != job)
            return;
        job_ = nullptr;
        if (auto browser = std::exchange(closing_popup_, nullptr))
            CefPostTask(TID_UI, base::BindOnce([](CefRefPtr<CefBrowser> popup) {
                if (popup->IsValid())
                    popup->GetHost()->CloseBrowser(true);
            }, browser));
    }

    CefRefPtr<Job> job_;
    CefRefPtr<CefBrowser> closing_popup_;
    uint64_t revision_ = 0;
    std::optional<std::chrono::steady_clock::time_point> requested_;
    bool reset_before_print_ = false;
    int waiting_document_ = 0;
    IMPLEMENT_REFCOUNTING(Printing);

  public:
    static void inherit() {
        int type, domain;
        socklen_t size = sizeof type;
        connected = fcntl(socket, F_GETFD) == 0 && fcntl(socket, F_SETFD, FD_CLOEXEC) == 0 &&
                    getsockopt(socket, SOL_SOCKET, SO_DOMAIN, &domain, &size) == 0 && domain == AF_UNIX &&
                    getsockopt(socket, SOL_SOCKET, SO_TYPE, &type, &size) == 0 && type == SOCK_DGRAM;
    }

    std::function<int()> allow;

    CefRefPtr<CefPrintHandler> handler() { return new Job(this); }

    bool choosing() const { return job_ && job_->choosing(); }
    bool active() const { return job_ != nullptr; }

    bool defer_close(CefRefPtr<CefBrowser> browser) {
        if (!active() || choosing())
            return false;
        closing_popup_ = browser;
        job_->Settle(browser);
        return true;
    }

    void request(CefRefPtr<CefBrowser> browser, int target) {
        const auto now = std::chrono::steady_clock::now();
        if (active() || (requested_ && now - *requested_ < request_lifetime))
            return;
        requested_ = now;
        if (!reset_before_print_)
            return browser->GetHost()->Print();
        waiting_document_ = target;
        if (!browser->IsLoading())
            resume(browser);
    }

    void resume(CefRefPtr<CefBrowser> browser) {
        const int target = std::exchange(waiting_document_, 0);
        if (!target || !requested_ || std::chrono::steady_clock::now() - *requested_ >= request_lifetime)
            return;
        const auto revision = revision_;
        auto ready = [&] {
            return revision == revision_ && !active() && browser->IsValid() && !browser->IsLoading() &&
                   document() == target;
        };
        if (!ready())
            return;
        browser->StopLoad();
        if (ready())
            browser->GetHost()->Print();
    }

    void cancel(CefRefPtr<CefBrowser> original = nullptr) {
        if (auto job = job_)
            job->Cancel(false, original);
        ++revision_;
        waiting_document_ = 0;
        requested_ = {};
    }

    void reply(CefRefPtr<CefBrowser> browser, int document, int id, std::string_view input) {
        if (auto job = job_)
            job->Reply(browser, document, id, input);
    }
};
