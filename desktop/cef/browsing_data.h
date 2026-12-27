#pragma once

#include "navigation.h"

// Chromium derives an unpacked extension's ID from its absolute path inside the sandbox.
class BrowsingData final : public CefClient, public CefRenderHandler, public CefLoadHandler,
                           public CefLifeSpanHandler, public CefDevToolsMessageObserver {
    static constexpr char page[] = "chrome-extension://nnhlaehnmfpbdkcpgocgofbmddmhjejg/clear.html";
    CefRefPtr<CefBrowser> browser_;
    CefRefPtr<CefRegistration> observer_;
    int &live_;
    int request_;
    std::string expression_;

  public:
    BrowsingData(int &live, int request) : live_(live), request_(request) {}

    void start(std::string_view input) {
        auto value = CefParseJSON(input.data(), input.size(), JSON_PARSER_RFC);
        auto args = value ? value->GetDictionary() : nullptr;
        if (!args || (!args->GetBool("cookies") && !args->GetBool("cache") && !args->GetBool("storage")))
            return finish(false);
        auto origin = args->GetString("scope").ToString();
        if (origin != "all" && !origin.starts_with("https://") && !origin.starts_with("http://"))
            return finish(false);
        expression_ = R"js((async ({scope, cookies, cache, storage}) => {
            const options = scope === 'all' ? {} : {origins: [scope]};
            await chrome.browsingData.remove(options, {
                cookies, cache, localStorage: storage, indexedDB: storage, cacheStorage: storage,
                serviceWorkers: storage, fileSystems: storage
            });
            return true;
        })()js" + CefWriteJSON(value, JSON_WRITER_DEFAULT).ToString() + ")";
        CefWindowInfo window;
        window.SetAsWindowless(0);
        if (!CefBrowserHost::CreateBrowserSync(window, this, page, {}, nullptr, nullptr))
            return finish(false);
        CefPostDelayedTask(TID_UI, base::BindOnce(&BrowsingData::finish, CefRefPtr<BrowsingData>(this), false), 60000);
    }

    void finish(bool success) {
        if (!request_)
            return;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "cleared");
        event->SetInt("request", std::exchange(request_, 0));
        event->SetBool("success", success);
        SendEvent(event);
        if (browser_)
            browser_->GetHost()->CloseBrowser(true);
    }

    CefRefPtr<CefRenderHandler> GetRenderHandler() override { return this; }
    void GetViewRect(CefRefPtr<CefBrowser>, CefRect &rect) override { rect = CefRect(0, 0, 1, 1); }
    void OnPaint(CefRefPtr<CefBrowser>, PaintElementType, const RectList &, const void *, int, int) override {}
    CefRefPtr<CefLoadHandler> GetLoadHandler() override { return this; }
    CefRefPtr<CefLifeSpanHandler> GetLifeSpanHandler() override { return this; }

    void OnAfterCreated(CefRefPtr<CefBrowser> browser) override {
        browser_ = browser;
        ++live_;
    }

    void OnBeforeClose(CefRefPtr<CefBrowser>) override {
        observer_ = nullptr;
        browser_ = nullptr;
        finish(false);
        if (!--live_)
            CefQuitMessageLoop();
    }

    void OnLoadEnd(CefRefPtr<CefBrowser> browser, CefRefPtr<CefFrame> frame, int status) override {
        if (!request_ || observer_ || !frame->IsMain())
            return;
        if (status != 200 || frame->GetURL() != page)
            return finish(false);
        auto host = browser->GetHost();
        observer_ = host->AddDevToolsMessageObserver(this);
        auto params = CefDictionaryValue::Create();
        params->SetString("expression", expression_);
        params->SetBool("awaitPromise", true);
        if (!observer_ || !host->ExecuteDevToolsMethod(0, "Runtime.evaluate", params))
            finish(false);
    }

    void OnDevToolsMethodResult(CefRefPtr<CefBrowser>, int, bool ok, const void *data, size_t size) override {
        auto value = ok ? CefParseJSON(data, size, JSON_PARSER_RFC) : nullptr;
        auto reply = value ? value->GetDictionary() : nullptr;
        auto result = reply ? reply->GetDictionary("result") : nullptr;
        finish(result && result->GetBool("value") && !reply->HasKey("exceptionDetails"));
    }

    IMPLEMENT_REFCOUNTING(BrowsingData);
};
