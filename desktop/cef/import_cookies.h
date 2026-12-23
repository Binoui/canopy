#pragma once

#include "include/cef_cookie.h"
#include "navigation.h"
#include <ctime>

class ImportCookies final : public CefSetCookieCallback, public CefCompletionCallback {
  public:
    ImportCookies(int request, bool flush) : request_(request), flush_(flush) {}

    void write(std::string_view json) {
        auto value = CefParseJSON(json.data(), json.size(), JSON_PARSER_RFC);
        auto rows = value ? value->GetList() : nullptr;
        auto manager = CefCookieManager::GetGlobalManager(nullptr);
        if (!manager || !rows || !rows->GetSize())
            return reply(false);
        for (size_t i = 0; i < rows->GetSize(); ++i) {
            auto row = rows->GetDictionary(i);
            if (!row || !set(manager, row))
                failed_ = true;
        }
        if (!pending_)
            finish();
    }

    void OnComplete(bool success) override {
        failed_ |= !success;
        if (!--pending_)
            finish();
    }

    void OnComplete() override { reply(true); }

  private:
    bool set(CefRefPtr<CefCookieManager> manager, CefRefPtr<CefDictionaryValue> row) {
        const auto domain = row->GetString("domain").ToString();
        const auto host = domain.substr(domain.starts_with('.') ? 1 : 0);
        const auto url = "https://" + host + "/";
        CefURLParts parts;
        if (host.empty() || host.starts_with('.') || !CefParseURL(url, parts) ||
            CefString(&parts.host).ToString() != host)
            return false;
        CefCookie cookie;
        if (domain.starts_with('.'))
            CefString(&cookie.domain) = domain;
        CefString(&cookie.path) = row->GetString("path");
        CefString(&cookie.name) = row->GetString("name");
        CefString(&cookie.value) = row->GetString("value");
        cookie.secure = row->GetBool("secure");
        cookie.httponly = row->GetBool("http_only");
        auto same_site = row->GetString("same_site");
        if (same_site == "Strict")
            cookie.same_site = CEF_COOKIE_SAME_SITE_STRICT_MODE;
        else if (same_site == "Lax")
            cookie.same_site = CEF_COOKIE_SAME_SITE_LAX_MODE;
        else if (same_site == "None" && cookie.secure)
            cookie.same_site = CEF_COOKIE_SAME_SITE_NO_RESTRICTION;
        else
            return false;
        if (row->GetType("expires") != VTYPE_NULL) {
            const double seconds = row->GetType("expires") == VTYPE_INT
                                       ? row->GetInt("expires")
                                       : row->GetDouble("expires");
            if (seconds <= std::time(nullptr))
                return true;
            if (seconds > 253402300799.)
                return false;
            CefTime time(static_cast<time_t>(seconds));
            if (!cef_time_to_basetime(&time, &cookie.expires))
                return false;
            cookie.has_expires = true;
        }
        if (!manager->SetCookie(url, cookie, this))
            return false;
        ++pending_;
        return true;
    }

    void finish() {
        if (failed_ || !flush_)
            return reply(!failed_);
        auto manager = CefCookieManager::GetGlobalManager(nullptr);
        if (!manager || !manager->FlushStore(this))
            reply(false);
    }

    void reply(bool success) {
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "cookies");
        event->SetInt("request", request_);
        event->SetBool("success", success);
        SendEvent(event);
    }

    const int request_;
    const bool flush_;
    size_t pending_ = 0;
    bool failed_ = false;
    IMPLEMENT_REFCOUNTING(ImportCookies);
};
