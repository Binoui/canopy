#pragma once

#include "navigation.h"
#include <map>
#include <string>

class Downloads final : public CefDownloadHandler {
    static std::string path(uint32_t id) { return "/tmp/probe/incoming/" + std::to_string(id); }

    struct Control {
        explicit Control(Downloads *owner) : owner(owner) {}

        Downloads *owner;
        CefRefPtr<CefDownloadItemCallback> callback;
        bool started = false;
        bool cancel_requested = false;
    };

  public:
    using Controls = std::map<uint32_t, Control>;

    explicit Downloads(Controls &controls) : controls_(controls) {}

    static void cancel(Controls &controls, uint32_t id) {
        auto it = controls.find(id);
        if (it == controls.end())
            return;
        if (auto callback = it->second.callback)
            callback->Cancel();
        else
            it->second.cancel_requested = true;
    }

    bool pending() const {
        return std::any_of(controls_.begin(), controls_.end(), [this](const auto &entry) {
            return entry.second.owner == this && entry.second.started;
        });
    }

    void close() {
        std::erase_if(controls_, [this](const auto &entry) {
            if (entry.second.owner != this)
                return false;
            if (entry.second.started)
                SendEvent(update(entry.first, "interrupted"));
            return true;
        });
    }

    bool finish_before_close() {
        active = false;
        finishing_ = pending();
        return finishing_;
    }

    bool active = true;

    static void start(CefRefPtr<CefBrowserHost> host, const std::string &url) {
        CefURLParts parts;
        if (!CefParseURL(url, parts) || !parts.host.length || parts.username.length || parts.password.length)
            return;
        const auto scheme = CefString(&parts.scheme).ToString();
        if (scheme == "http" || scheme == "https")
            host->StartDownload(CefString(&parts.spec));
    }

    bool OnBeforeDownload(CefRefPtr<CefBrowser>, CefRefPtr<CefDownloadItem> item, const CefString &name,
                          CefRefPtr<CefBeforeDownloadCallback> callback) override {
        if (!active || !item->IsValid() || !item->IsInProgress())
            return true;
        const auto id = item->GetId();
        controls_.try_emplace(id, this).first->second.started = true;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "download");
        event->SetString("id", std::to_string(id));
        event->SetString("name", name);
        const auto url = item->GetURL().ToString();
        if (url.size() <= 65536 && (url.starts_with("https://") || url.starts_with("http://")))
            event->SetString("url", url);
        SendEvent(event);
        progress(item);
        callback->Continue(path(id), false);
        return true;
    }

    void OnDownloadUpdated(CefRefPtr<CefBrowser> browser, CefRefPtr<CefDownloadItem> item,
                           CefRefPtr<CefDownloadItemCallback> callback) override {
        if (!item->IsValid())
            return;
        const auto id = item->GetId();
        if (item->IsInProgress()) {
            // CEF can supply the cancel callback before OnBeforeDownload.
            auto &control = controls_.try_emplace(id, this).first->second;
            control.callback = callback;
            if (std::exchange(control.cancel_requested, false))
                return callback->Cancel();
            if (control.started)
                progress(item);
            return;
        }
        auto node = controls_.extract(id);
        if (!node || !node.mapped().started)
            return;
        if (item->IsComplete() && item->GetFullPath().ToString() == path(id) && item->GetReceivedBytes() >= 0) {
            auto event = update(id, "complete");
            event->SetString("received", std::to_string(item->GetReceivedBytes()));
            SendEvent(event);
        } else {
            SendEvent(update(id, item->IsCanceled() ? "canceled" : "interrupted"));
        }
        if (finishing_ && !pending() && browser)
            browser->GetHost()->CloseBrowser(true);
    }

  private:
    Controls &controls_;
    bool finishing_ = false;

    static CefRefPtr<CefDictionaryValue> update(uint32_t id, const char *state) {
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "downloadupdate");
        event->SetString("id", std::to_string(id));
        event->SetString("state", state);
        return event;
    }

    static void progress(CefRefPtr<CefDownloadItem> item) {
        auto event = update(item->GetId(), "progress");
        event->SetString("received", std::to_string(std::max<int64_t>(0, item->GetReceivedBytes())));
        event->SetString("total", std::to_string(std::max<int64_t>(0, item->GetTotalBytes())));
        SendEvent(event);
    }

    IMPLEMENT_REFCOUNTING(Downloads);
};
