#pragma once
#include "include/base/cef_bind.h"
#include "include/cef_client.h"
#include "include/cef_parser.h"
#include "include/wrapper/cef_closure_task.h"
#include <charconv>
#include <cstdio>
#include <optional>
#include <string>
#include <string_view>

inline void SendEvent(CefRefPtr<CefDictionaryValue> event) {
    if (!CefCurrentlyOn(TID_UI)) {
        CefPostTask(TID_UI, base::BindOnce(&SendEvent, event));
        return;
    }
    auto value = CefValue::Create();
    value->SetDictionary(event);
    auto json = CefWriteJSON(value, JSON_WRITER_DEFAULT).ToString();
    if (json.empty() || json.size() > 1024 * 1024)
        return;
    const uint32_t header[] = {UINT32_MAX, uint32_t(json.size())};
    if (fwrite(header, sizeof header, 1, stdout) != 1 ||
        fwrite(json.data(), 1, json.size(), stdout) != json.size() || fflush(stdout))
        std::exit(1);
}

class Navigation {
    struct Request {
        int id;
        std::string url;
        bool accepted;
    };
    std::optional<Request> pending_;
    int document_ = 0;
    int entry_index_ = -1;
    int first_section_ = -1;
    int last_section_ = -1;
    std::string document_url_;

    static bool web(std::string_view url) {
        return url.starts_with("https://") || url.starts_with("http://");
    }

  public:
    static int next_document() {
        static int id = 0;
        return ++id;
    }

    int document() const { return document_url_.empty() ? 0 : document_; }

    void load(CefRefPtr<CefBrowser> browser, std::string_view args) {
        int id;
        const char *end = args.data() + args.size();
        auto [space, ec] = std::from_chars(args.data(), end, id);
        if (ec != std::errc{} || space == end || *space != ' ' || id <= 0)
            return;
        CefURLParts parts;
        if (!CefParseURL(std::string(space + 1, end), parts)) {
            reject(id, ERR_INVALID_URL);
            return;
        }
        std::string url = CefString(&parts.spec).ToString();
        if (!web(url)) {
            reject(id, ERR_INVALID_URL);
            return;
        }
        pending_ = Request{id, url, false};
        browser->GetMainFrame()->LoadURL(url);
    }

    void stop(CefRefPtr<CefBrowser> browser) {
        pending_.reset();
        browser->StopLoad();
    }

    void blank(CefRefPtr<CefBrowser> browser) {
        stop(browser);
        document_url_.clear();
        browser->GetMainFrame()->LoadURL("about:blank");
    }

    bool allow(const std::string &url, bool redirect) {
        if (url == "about:blank" && document_url_.empty())
            return true;
        if (!web(url))
            return false;
        if (pending_ && (url == pending_->url || (redirect && pending_->accepted))) {
            pending_->accepted = true;
            pending_->url = url;
        }
        return true;
    }

    void commit(CefRefPtr<CefBrowser> browser, const std::string &url) {
        if (!web(url))
            return;
        const auto entry = browser->GetHost()->GetVisibleNavigationEntry();
        const auto original = entry ? entry->GetOriginalURL().ToString() : "";
        const bool issued =
            pending_ && pending_->accepted && (pending_->url == url || pending_->url == original);
        document_url_ = url;
        document_ = next_document();
        entry_index_ = -1;
        resume(issued ? pending_->id : 0);
        if (issued)
            pending_.reset();
    }

    void resume(int request) const {
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "commit");
        event->SetInt("request", request);
        event->SetInt("document", document_);
        event->SetString("url", document_url_);
        SendEvent(event);
    }

    void section(CefRefPtr<CefBrowser> browser, int direction) const {
        if (pending_ || entry_index_ < 0)
            return;
        if (direction == -1 && entry_index_ > first_section_ && browser->CanGoBack())
            browser->GoBack();
        if (direction == 1 && entry_index_ < last_section_ && browser->CanGoForward())
            browser->GoForward();
    }

    void address(CefRefPtr<CefBrowser> browser, const std::string &url, int index) {
        const bool added = entry_index_ >= 0 && index > entry_index_;
        const auto resource = [](std::string_view s) { return s.substr(0, s.find('#')); };
        if (entry_index_ < 0 || index < first_section_ || resource(url) != resource(document_url_))
            first_section_ = last_section_ = index;
        else if (index > last_section_)
            last_section_ = index;
        entry_index_ = index;
        if (document_url_.empty() || !web(url) || url == document_url_)
            return;
        // CEF skips OnBeforeBrowse and OnLoadStart for fragment-only loads.
        if (pending_ && pending_->url == url) {
            pending_->accepted = true;
            commit(browser, url);
            return;
        }
        document_url_ = url;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "location");
        event->SetBool("added", added);
        event->SetInt("document", document_);
        event->SetString("url", url);
        SendEvent(event);
    }

    void failed(int code, const std::string &url) {
        const bool issued = pending_ && pending_->url == url;
        if (!issued && code == ERR_ABORTED)
            return;
        reject(issued ? pending_->id : 0, code);
        if (issued)
            pending_.reset();
    }

    static void reject(int id, int code) {
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "failed");
        event->SetInt("request", id);
        event->SetInt("code", code);
        SendEvent(event);
    }

    void title(const CefString &title) const {
        if (!document_ || title.empty())
            return;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "title");
        event->SetInt("document", document_);
        event->SetString("title", title);
        SendEvent(event);
    }
};
