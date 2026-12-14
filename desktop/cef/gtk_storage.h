#pragma once

#include "include/cef_devtools_message_observer.h"
#include "include/wrapper/cef_stream_resource_handler.h"
#include <iostream>

// In the offline helper every navigation gets the same inert document. Let
// Chromium select its own storage partition and encode its own LevelDB records.
class GtkStorage final : public CefClient, public CefLifeSpanHandler, public CefRequestHandler,
                         public CefResourceRequestHandler, public CefLoadHandler,
                         public CefRenderHandler, public CefDevToolsMessageObserver {
    CefRefPtr<CefRegistration> observer_;
    std::string origin_, rows_;
    int request_ = 0;
    bool complete_ = false, closing_ = false;

    void close(CefRefPtr<CefBrowser> browser) {
        if (!closing_) {
            closing_ = true;
            browser->GetHost()->CloseBrowser(true);
        }
    }

    void next(CefRefPtr<CefBrowser> browser) {
        std::string line;
        if (!std::getline(std::cin, line)) {
            complete_ = std::cin.eof();
            close(browser);
            return;
        }
        auto tab = line.find('\t');
        if (tab == line.npos) {
            close(browser);
            return;
        }
        origin_ = line.substr(0, tab);
        rows_ = line.substr(tab + 1);
        browser->GetMainFrame()->LoadURL(origin_ + "/");
    }

  public:
    CefRefPtr<CefRenderHandler> GetRenderHandler() override { return this; }
    void GetViewRect(CefRefPtr<CefBrowser>, CefRect &rect) override { rect = CefRect(0, 0, 1, 1); }
    void OnPaint(CefRefPtr<CefBrowser>, PaintElementType, const RectList &, const void *, int, int) override {}
    CefRefPtr<CefLifeSpanHandler> GetLifeSpanHandler() override { return this; }
    CefRefPtr<CefRequestHandler> GetRequestHandler() override { return this; }
    CefRefPtr<CefLoadHandler> GetLoadHandler() override { return this; }

    CefRefPtr<CefResourceRequestHandler> GetResourceRequestHandler(
        CefRefPtr<CefBrowser>, CefRefPtr<CefFrame>, CefRefPtr<CefRequest>, bool, bool,
        const CefString &, bool &disable_default) override {
        disable_default = true;
        return this;
    }

    CefRefPtr<CefResourceHandler> GetResourceHandler(
        CefRefPtr<CefBrowser>, CefRefPtr<CefFrame>, CefRefPtr<CefRequest>) override {
        static char blank[] = "<!doctype html><title>Canopy storage import</title>";
        return new CefStreamResourceHandler(200, "OK", "text/html",
            {{"Cache-Control", "no-store"}, {"Content-Security-Policy", "default-src 'none'"}},
            CefStreamReader::CreateForData(blank, sizeof(blank) - 1));
    }

    void OnLoadEnd(CefRefPtr<CefBrowser> browser, CefRefPtr<CefFrame> frame, int status) override {
        if (!frame->IsMain() || closing_)
            return;
        auto host = browser->GetHost();
        auto params = CefDictionaryValue::Create();
        if (!observer_) {
            observer_ = host->AddDevToolsMessageObserver(this);
            params->SetBool("bypass", true);
            request_ = host->ExecuteDevToolsMethod(0, "Network.setBypassServiceWorker", params);
        } else if (status == 200 && frame->GetURL().ToString() == origin_ + "/") {
            // The input is serialized by Rust as JSON arrays of string pairs.
            params->SetString("expression", "(() => { if (location.origin !== '" + origin_ +
                "' || document.title !== 'Canopy storage import') return false;"
                "for (const [k,v] of " + rows_ + ") {"
                "if (localStorage.getItem(k) === null) localStorage.setItem(k,v);"
                "} return true; })()");
            params->SetBool("silent", true);
            request_ = host->ExecuteDevToolsMethod(0, "Runtime.evaluate", params);
        } else {
            close(browser);
        }
        if (!request_)
            close(browser);
    }

    void OnDevToolsMethodResult(CefRefPtr<CefBrowser> browser, int id, bool ok,
                                const void *data, size_t size) override {
        if (closing_ || id != request_)
            return;
        if (ok && !origin_.empty()) {
            auto result = CefParseJSON(data, size, JSON_PARSER_RFC);
            auto value = result ? result->GetDictionary()->GetDictionary("result") : nullptr;
            ok = value && value->GetBool("value");
        }
        if (ok)
            CefPostTask(TID_UI, base::BindOnce(&GtkStorage::next, CefRefPtr<GtkStorage>(this), browser));
        else
            close(browser);
    }

    void OnBeforeClose(CefRefPtr<CefBrowser>) override {
        observer_ = nullptr;
        CefQuitMessageLoop();
    }

    static bool run() {
        CefWindowInfo window;
        window.SetAsWindowless(0);
        CefRefPtr<GtkStorage> job = new GtkStorage;
        auto browser = CefBrowserHost::CreateBrowserSync(window, job, "about:blank", {}, nullptr, nullptr);
        if (!browser)
            return false;
        CefPostDelayedTask(TID_UI, base::BindOnce(&GtkStorage::close, job, browser), 120000);
        CefRunMessageLoop();
        return job->complete_;
    }

    IMPLEMENT_REFCOUNTING(GtkStorage);
};
