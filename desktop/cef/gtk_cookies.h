#pragma once

#include "include/base/cef_bind.h"
#include "include/cef_cookie.h"
#include "include/cef_app.h"
#include "include/wrapper/cef_closure_task.h"

#include <array>
#include <charconv>
#include <ctime>
#include <iostream>
#include <set>
#include <string>
#include <tuple>

namespace gtk_cookies {
using Key = std::tuple<std::string, std::string, std::string>;

// SoupCookieJarText writes Netscape rows with an optional eighth SameSite field.
inline bool parse(std::string_view line, CefCookie &cookie, std::string &url, Key &key) {
    constexpr std::string_view prefix = "#HttpOnly_";
    cookie.httponly = line.starts_with(prefix);
    if (cookie.httponly)
        line.remove_prefix(prefix.size());
    if (line.empty() || line.front() == '#' || line.size() > 16384 ||
        line.find_first_of("\r\0", 0, 2) != line.npos)
        return false;
    std::array<std::string, 8> fields;
    size_t count = 0;
    for (;;) {
        if (count == fields.size())
            return false;
        auto tab = line.find('\t');
        fields[count++] = line.substr(0, tab);
        if (tab == line.npos)
            break;
        line.remove_prefix(tab + 1);
    }
    auto &[domain, subdomains, path, secure, expiry, name, value, same_site] = fields;
    if (count < 7 || name.empty() || !path.starts_with('/') ||
        (secure != "TRUE" && secure != "FALSE") ||
        subdomains != (domain.starts_with('.') ? "TRUE" : "FALSE"))
        return false;
    auto host = domain.substr(domain.starts_with('.') ? 1 : 0);
    if (host.empty() || host.starts_with('.') ||
        host.find_first_not_of("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.-_") != host.npos)
        return false;
    CefURLParts parts;
    url = "https://" + host + "/";
    if (!CefParseURL(url, parts) || CefString(&parts.host).ToString() != host)
        return false;
    time_t expires = 0;
    auto end = expiry.data() + expiry.size();
    auto [ptr, error] = std::from_chars(expiry.data(), end, expires);
    if (error != std::errc{} || ptr != end || expires <= std::time(nullptr))
        return false;
    CefTime time(expires);
    if (!cef_time_to_basetime(&time, &cookie.expires))
        return false;
    cookie.has_expires = true;
    cookie.secure = secure == "TRUE";
    if (same_site == "Strict")
        cookie.same_site = CEF_COOKIE_SAME_SITE_STRICT_MODE;
    else if (same_site == "Lax")
        cookie.same_site = CEF_COOKIE_SAME_SITE_LAX_MODE;
    else if (same_site == "None" && cookie.secure)
        cookie.same_site = CEF_COOKIE_SAME_SITE_NO_RESTRICTION;
    else if (count == 8)
        return false;
    if (subdomains == "TRUE")
        CefString(&cookie.domain) = domain;
    CefString(&cookie.path) = path;
    CefString(&cookie.name) = name;
    CefString(&cookie.value) = value;
    key = {domain, path, name};
    return true;
}

class Import final : public CefSetCookieCallback, public CefCompletionCallback {
  public:
    std::set<Key> existing;
    bool complete = false;

    void write() {
        auto manager = CefCookieManager::GetGlobalManager(nullptr);
        std::string line, url;
        Key key;
        while (std::getline(std::cin, line)) {
            CefCookie cookie;
            if (parse(line, cookie, url, key) && existing.insert(key).second &&
                manager->SetCookie(url, cookie, this))
                ++pending_;
        }
        if (!std::cin.eof())
            CefQuitMessageLoop();
        else if (!pending_)
            flush();
    }

    void OnComplete(bool success) override {
        if (success)
            ++accepted_;
        if (!--pending_)
            flush();
    }

    void OnComplete() override {
        fprintf(stderr, "GTK cookies imported: %zu\n", accepted_);
        complete = true;
        CefQuitMessageLoop();
    }

  private:
    void flush() {
        if (!CefCookieManager::GetGlobalManager(nullptr)->FlushStore(this))
            CefQuitMessageLoop();
    }
    size_t pending_ = 0, accepted_ = 0;
    IMPLEMENT_REFCOUNTING(Import);
};

class Existing final : public CefCookieVisitor {
  public:
    explicit Existing(CefRefPtr<Import> job) : job_(job) {}
    bool Visit(const CefCookie &cookie, int, int, bool &) override {
        job_->existing.emplace(CefString(&cookie.domain).ToString(), CefString(&cookie.path).ToString(),
                               CefString(&cookie.name).ToString());
        return true;
    }
    // CEF releases the visitor even if the store is empty and Visit never ran.
    ~Existing() override {
        CefPostTask(TID_UI, base::BindOnce(&Import::write, job_));
    }

  private:
    CefRefPtr<Import> job_;
    IMPLEMENT_REFCOUNTING(Existing);
};

inline bool run() {
    CefRefPtr<Import> job = new Import;
    CefPostTask(TID_UI, base::BindOnce([](CefRefPtr<Import> job) {
        auto manager = CefCookieManager::GetGlobalManager(nullptr);
        if (!manager || !manager->VisitAllCookies(new Existing(job)))
            CefQuitMessageLoop();
    }, job));
    CefPostDelayedTask(TID_UI, base::BindOnce(&CefQuitMessageLoop), 60000);
    CefRunMessageLoop();
    return job->complete;
}
} // namespace gtk_cookies
