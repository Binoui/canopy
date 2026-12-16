#pragma once

#include "navigation.h"
#include <set>
#include <string>

class Downloads final : public CefDownloadHandler {
    static std::string path(uint32_t id) { return "/tmp/probe/incoming/" + std::to_string(id); }

    std::set<uint32_t> pending_;
    bool finishing_ = false;

  public:
    bool pending() const { return !pending_.empty(); }

    bool finish_before_close() {
        active = false;
        finishing_ = !pending_.empty();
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
        pending_.insert(item->GetId());
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "download");
        event->SetInt("id", item->GetId());
        event->SetString("name", name);
        const auto url = item->GetURL().ToString();
        if (url.size() <= 65536 && (url.starts_with("https://") || url.starts_with("http://")))
            event->SetString("url", url);
        SendEvent(event);
        callback->Continue(path(item->GetId()), false);
        return true;
    }

    void OnDownloadUpdated(CefRefPtr<CefBrowser> browser, CefRefPtr<CefDownloadItem> item,
                           CefRefPtr<CefDownloadItemCallback>) override {
        if (!item->IsValid() || item->IsInProgress() || !pending_.erase(item->GetId()))
            return;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "downloaded");
        event->SetInt("id", item->GetId());
        event->SetBool("complete", item->IsComplete() && item->GetFullPath().ToString() == path(item->GetId()));
        SendEvent(event);
        if (finishing_ && pending_.empty() && browser)
            browser->GetHost()->CloseBrowser(true);
    }

    IMPLEMENT_REFCOUNTING(Downloads);
};
