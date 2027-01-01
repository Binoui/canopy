#pragma once
#include "include/base/cef_bind.h"
#include "include/cef_client.h"
#include "include/cef_parser.h"
#include "include/wrapper/cef_closure_task.h"
#include <algorithm>
#include <cstdio>
#include <deque>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

inline void SendEvent(CefRefPtr<CefDictionaryValue> event) {
    if (!CefCurrentlyOn(TID_UI)) {
        CefPostTask(TID_UI, base::BindOnce(&SendEvent, event));
        return;
    }
    auto value = CefValue::Create();
    value->SetDictionary(event);
    auto json = CefWriteJSON(value, JSON_WRITER_DEFAULT).ToString();
    constexpr size_t max_event_bytes = 2 * 1024 * 1024;
    if (json.empty() || json.size() > max_event_bytes)
        return;
    const uint32_t header[] = {UINT32_MAX, uint32_t(json.size())};
    if (fwrite(header, sizeof header, 1, stdout) != 1 ||
        fwrite(json.data(), 1, json.size(), stdout) != json.size() || fflush(stdout))
        std::exit(1);
}

class Navigation {
    using Dict = CefRefPtr<CefDictionaryValue>;
    struct Load {
        int request;
        std::string url;
        bool accepted, reload;
    };
    struct Traversal {
        int request;
        int method;
        int entry;
        bool consent;
    };
    struct Notice {
        int method;
        Dict event;
        std::optional<Traversal> traversal;
    };
    struct Reply {
        int id;
        bool ok;
        std::string data;
    };
    std::vector<Reply> early_;
    int submitting_ = 0;
    int lifecycle_method_ = 0, freeze_token_ = 0;
    bool frozen_ = false, retried_thaw_ = false;
    std::optional<Load> load_;
    std::optional<Traversal> traversal_;
    std::deque<Notice> notices_;
    int document_ = 0;
    int previous_ = 0;
    struct Submission {
        std::string url;
        bool named_target_reuse;
    };
    std::optional<Submission> submission_;
    std::string requested_get_, committed_get_;
    int published_ = 0;
    int closing_ = 0;
    static constexpr const char *close_url_ = "https://close.canopy.invalid/";

    void flush() {
        while (!notices_.empty() && !notices_.front().method) {
            auto &notice = notices_.front();
            auto event = notice.event;
            if (auto target = notice.traversal) {
                auto entries = event->GetList("entries");
                if (event->GetBool("traversal") || event->GetInt("previous") != event->GetInt("document") ||
                    (entries->GetSize() && entries->GetInt(event->GetInt("index")) == target->entry)) {
                    event->SetInt("request", target->request);
                    if (traversal_ && traversal_->request == target->request)
                        traversal_.reset();
                }
            }
            if (event->GetString("event") == "commit")
                published_ = event->GetInt("document");
            SendEvent(event);
            notices_.pop_front();
        }
    }

    static void snapshot(Dict event, Dict reply) {
        auto ids = CefListValue::Create();
        int index = 0;
        if (auto entries = reply ? reply->GetList("entries") : nullptr) {
            index = reply->GetInt("currentIndex");
            for (size_t i = 0; i < entries->GetSize(); ++i) {
                auto item = entries->GetDictionary(i);
                if (!item || item->GetInt("id") <= 0)
                    break;
                ids->SetInt(i, item->GetInt("id"));
            }
            if (index < 0 || size_t(index) >= ids->GetSize() || ids->GetSize() != entries->GetSize()) {
                ids->Clear();
                index = 0;
            }
        }
        if (event->GetString("event") == "blockedpost") {
            event->SetInt("entry", ids->GetSize() ? ids->GetInt(index) : 0);
            return;
        }
        event->SetList("entries", ids);
        event->SetInt("index", index);
    }

    template <class Register>
    void submit(CefRefPtr<CefBrowser> browser, const char *method, Dict params, Register register_id) {
        // CEF can report results from any observer before returning this call's ID.
        ++submitting_;
        register_id(browser->GetHost()->ExecuteDevToolsMethod(0, method, params));
        if (--submitting_)
            return;
        for (const auto &reply : std::exchange(early_, {}))
            result(browser, reply.id, reply.ok, reply.data.data(), reply.data.size());
    }

    void read_history(CefRefPtr<CefBrowser> browser, Dict event, std::optional<Traversal> target) {
        notices_.push_back({-1, event, target});
        auto &notice = notices_.back();
        submit(browser, "Page.getNavigationHistory", nullptr, [&](int id) {
            notice.method = id;
            if (!id) {
                snapshot(event, nullptr);
                flush();
            }
        });
    }

  public:
    static int next_document() {
        static int id = 0;
        return ++id;
    }

    int document() const { return document_; }
    bool can_read(int document) const {
        return document && document == document_ && document == published_ && notices_.empty();
    }
    bool submitting() const { return submission_.has_value(); }
    bool submitting_to(const std::string &url) const { return submission_ && submission_->url == url; }
    bool loading() const { return load_.has_value(); }
    bool traversing() const { return traversal_.has_value(); }
    bool reloading() const { return load_ && load_->reload; }
    int pending_request() const { return traversal_ ? traversal_->request : load_ ? load_->request : 0; }

    static void closable(int request) {
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "closable");
        event->SetInt("request", request);
        SendEvent(event);
    }

    // A navigation asks the page about unsaved changes. Canceling it afterwards leaves the page
    // intact, while TryCloseBrowser would also run its unload handlers.
    void ask_close(CefRefPtr<CefBrowser> browser, int request) {
        closing_ = request;
        browser->GetMainFrame()->LoadURL(close_url_);
    }

    bool closing() const { return closing_; }

    void allow_close() {
        if (int request = std::exchange(closing_, 0))
            closable(request);
    }

    bool finish_close(const std::string &url) {
        if (!closing_ || url != close_url_)
            return false;
        allow_close();
        return true;
    }

    void stay(int request) {
        if (std::exchange(closing_, 0) || !request || pending_request() != request)
            return;
        traversal_.reset();
        load_.reset();
        submission_.reset();
        requested_get_.clear();
        reject(request, ERR_ABORTED, document_);
    }

    void notify(const char *kind, int token = 0) {
        if (!document_)
            return;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", kind);
        event->SetInt("document", document_);
        if (token)
            event->SetInt("token", token);
        if (std::string_view(kind) == "released")
            return SendEvent(event);
        notices_.push_back({0, event, std::nullopt});
        flush();
    }

    static bool web(std::string_view url) { return url.starts_with("https://") || url.starts_with("http://"); }

    void adopt(int request, const std::string &url) { load_ = Load{request, url, true, false}; }

    enum class LoadMode { Open, Reload, HardReload };

    bool load(CefRefPtr<CefBrowser> browser, int id, const std::string &address, LoadMode mode = LoadMode::Open) {
        CefURLParts parts;
        if (!CefParseURL(address, parts)) {
            reject(id, ERR_INVALID_URL);
            return false;
        }
        std::string url = CefString(&parts.spec).ToString();
        if (!web(url)) {
            reject(id, ERR_INVALID_URL);
            return false;
        }
        load_ = Load{id, url, false, mode != LoadMode::Open};
        if (mode == LoadMode::HardReload && committed_get_ == url) {
            auto entry = browser->GetHost()->GetVisibleNavigationEntry();
            if (entry && !entry->HasPostData() && entry->GetURL() == url) {
                browser->ReloadIgnoreCache();
                return true;
            }
        }
        browser->GetMainFrame()->LoadURL(url);
        return true;
    }

    void traverse(CefRefPtr<CefBrowser> browser, int request, int entry, bool consent) {
        auto params = CefDictionaryValue::Create();
        params->SetInt("entryId", entry);
        traversal_ = Traversal{request, 0, entry, consent};
        submit(browser, "Page.navigateToHistoryEntry", params, [&](int id) {
            if (!traversal_ || traversal_->request != request)
                return;
            if (id) {
                traversal_->method = id;
            } else {
                traversal_.reset();
                reject(request, ERR_FAILED);
            }
        });
    }

    bool stop(CefRefPtr<CefBrowser> browser, int request = 0) {
        if ((!load_ || (request && request != load_->request)) &&
            (!traversal_ || (request && request != traversal_->request)))
            return false;
        load_.reset();
        traversal_.reset();
        submission_.reset();
        requested_get_.clear();
        browser->StopLoad();
        return true;
    }

  private:
    int finish_pending(int request) {
        allow_close();
        if (load_)
            request = load_->request;
        if (traversal_)
            request = traversal_->request;
        for (const auto &notice : notices_) {
            if (notice.traversal)
                request = notice.traversal->request;
            else if (int id = notice.event->GetInt("request"))
                request = id;
        }
        notices_.clear();
        return request;
    }

  public:
    void closed(int provisional) {
        if (int pending = finish_pending(published_ ? 0 : provisional))
            reject(pending, ERR_ABORTED, published_);
        if (!published_)
            return;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "closed");
        event->SetInt("document", published_);
        SendEvent(event);
    }

    void crashed(int request) {
        request = finish_pending(request);
        if (!published_ && !request)
            return;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "crashed");
        event->SetInt("document", published_);
        event->SetInt("request", request);
        SendEvent(event);
    }

    void blank(CefRefPtr<CefBrowser> browser) {
        allow_close();
        stop(browser);
        document_ = previous_ = published_ = 0;
        lifecycle_method_ = 0;
        frozen_ = retried_thaw_ = false;
        submission_.reset();
        requested_get_.clear();
        committed_get_.clear();
        notices_.clear();
        browser->GetMainFrame()->LoadURL("about:blank");
    }

    bool allow(CefRefPtr<CefBrowser> browser, CefRefPtr<CefRequest> request, bool redirect, bool reuse) {
        auto url = request->GetURL().ToString();
        if (url == "about:blank" && !document_)
            return true;
        if (!web(url))
            return false;
        const auto type = request->GetTransitionType();
        const bool returning = type & TT_FORWARD_BACK_FLAG;
        const bool post = request->GetMethod() == "POST";
        if (post && (type & TT_SOURCE_MASK) == TT_RELOAD && !returning)
            return false;
        if (post && returning) {
            if (!traversal_ || !std::exchange(traversal_->consent, false)) {
                // The pending cursor points at the requested entry only until we cancel.
                auto event = CefDictionaryValue::Create();
                event->SetString("event", "blockedpost");
                event->SetInt("document", document_);
                read_history(browser, event, std::nullopt);
                return false;
            }
        }
        requested_get_ = request->GetMethod() == "GET" ? url : std::string{};
        if (redirect) {
            if (submission_)
                submission_->url = url;
        } else {
            submission_.reset();
            if (post && !returning)
                submission_ = Submission{url, reuse};
            if (document_ && !traversal_ && !load_)
                notify("browsing");
        }
        if (load_ && (url == load_->url || (redirect && load_->accepted))) {
            load_->accepted = true;
            load_->url = url;
        }
        return true;
    }

    void start(const std::string &url) {
        if (web(url)) {
            committed_get_ = std::exchange(requested_get_, {});
            if (committed_get_ != url)
                committed_get_.clear();
            document_ = next_document();
            allow_close();
        }
    }

    void address(CefRefPtr<CefBrowser> browser, CefRefPtr<CefNavigationEntry> entry) {
        const auto url = entry->GetURL().ToString();
        if (!document_ || !web(url))
            return;
        const bool full = previous_ != document_;
        const bool returning = entry->GetTransitionType() & TT_FORWARD_BACK_FLAG;
        int request = 0;
        if (load_ && (load_->url == url || (load_->accepted && load_->url == entry->GetOriginalURL().ToString()))) {
            request = load_->request;
            load_.reset();
        }
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "commit");
        event->SetInt("request", request);
        event->SetInt("previous", previous_);
        event->SetInt("document", document_);
        event->SetString("url", url);
        event->SetBool("get", committed_get_ == url && !entry->HasPostData());
        event->SetBool("post", entry->HasPostData());
        event->SetBool("submission", full && !returning && (submission_ || entry->HasPostData()));
        event->SetBool("named_target_reuse", full && !returning && submitting_to(url) &&
                                             submission_->named_target_reuse);
        event->SetBool("traversal", returning);
        if (full)
            submission_.reset();
        previous_ = document_;
        auto target = traversal_;
        if (full || returning)
            traversal_.reset();
        read_history(browser, event, target);
    }

    void freeze(CefRefPtr<CefBrowser> browser, bool frozen, int token, bool retry = false) {
        if (frozen)
            freeze_token_ = token;
        if (frozen == frozen_)
            return;
        auto params = CefDictionaryValue::Create();
        params->SetString("state", frozen ? "frozen" : "active");
        frozen_ = frozen;
        retried_thaw_ = retry;
        submit(browser, "Page.setWebLifecycleState", params, [&](int id) {
            lifecycle_method_ = id;
            if (!id)
                lifecycle_result(browser, false);
        });
    }

    void lifecycle_result(CefRefPtr<CefBrowser> browser, bool ok) {
        lifecycle_method_ = 0;
        if (!ok) {
            frozen_ = !frozen_;
            if (frozen_ && !retried_thaw_)
                return freeze(browser, false, 0, true);
        }
        if (!frozen_)
            notify("awake", freeze_token_);
    }

    void result(CefRefPtr<CefBrowser> browser, int id, bool ok, const void *data, size_t size) {
        if (submitting_) {
            early_.push_back({id, ok, size ? std::string(static_cast<const char *>(data), size) : std::string()});
            return;
        }
        if (lifecycle_method_ && id == lifecycle_method_)
            return lifecycle_result(browser, ok);
        if (traversal_ && id == traversal_->method) {
            if (!ok) {
                reject(traversal_->request, ERR_FAILED);
                traversal_.reset();
            }
            return;
        }
        auto notice = std::find_if(notices_.begin(), notices_.end(), [id](const Notice &n) { return n.method == id; });
        if (notice == notices_.end())
            return;
        auto value = ok ? CefParseJSON(data, size, JSON_PARSER_RFC) : nullptr;
        snapshot(notice->event, value ? value->GetDictionary() : nullptr);
        notice->method = 0;
        flush();
    }

    void cancel_submission() { submission_.reset(); }

    int failed(int code, const std::string &url) {
        if (submitting_to(url))
            cancel_submission();
        const int request = traversal_ ? traversal_->request : load_ && load_->url == url ? load_->request : 0;
        if (request || code != ERR_ABORTED)
            reject(request, code, document_);
        if (request) {
            traversal_.reset();
            load_.reset();
        }
        return request;
    }

    static void reject(int id, int code, int document = 0) {
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "failed");
        event->SetInt("request", id);
        event->SetInt("document", document);
        event->SetInt("code", code);
        SendEvent(event);
    }

    void title(const CefString &title) {
        if (!document_ || title.empty())
            return;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "title");
        event->SetInt("document", document_);
        event->SetString("title", title);
        notices_.push_back({0, event, std::nullopt});
        flush();
    }
};
