#pragma once

#include "include/cef_devtools_message_observer.h"
#include "navigation.h"
#include "worker_script.h"

class WorkerNotifications final : public CefDevToolsMessageObserver {
    using Dict = CefRefPtr<CefDictionaryValue>;

    static void install(CefRefPtr<CefBrowser> browser, Dict attached) {
        if (!browser->IsValid())
            return;
        auto host = browser->GetHost();
        auto session = attached->GetString("sessionId");
        int id = 0;
        auto send = [&](const char *method, Dict params = nullptr) {
            auto call = CefDictionaryValue::Create();
            call->SetInt("id", ++id);
            call->SetString("method", method);
            if (params)
                call->SetDictionary("params", params);
            auto value = CefValue::Create();
            value->SetDictionary(call);
            auto message = CefDictionaryValue::Create();
            message->SetString("sessionId", session);
            message->SetString("message", CefWriteJSON(value, JSON_WRITER_DEFAULT));
            host->ExecuteDevToolsMethod(0, "Target.sendMessageToTarget", message);
        };
        auto target = attached->GetDictionary("targetInfo");
        auto frame = browser->GetMainFrame();
        CefURLParts worker, page;
        if (target && target->GetString("type") == "service_worker" && frame && frame->IsValid() &&
            CefParseURL(target->GetString("url"), worker) && CefParseURL(frame->GetURL(), page) &&
            !CefString(&page.origin).empty() &&
            (CefString(&page.scheme) == "https" || CefString(&page.scheme) == "http") &&
            CefString(&worker.origin) == CefString(&page.origin)) {
            auto params = CefDictionaryValue::Create();
            params->SetString("expression", workerScript);
            send("Runtime.evaluate", params);
        }
        if (attached->GetBool("waitingForDebugger"))
            send("Runtime.runIfWaitingForDebugger");
    }

  public:
    static CefRefPtr<CefRegistration> attach(CefRefPtr<CefBrowser> browser) {
        auto host = browser->GetHost();
        auto observer = host->AddDevToolsMessageObserver(new WorkerNotifications);
        // Chromium also pauses dedicated workers at startup. Include them so
        // install() can resume them without injecting the service worker script.
        auto params = CefParseJSON(R"({
            "autoAttach":true, "waitForDebuggerOnStart":true, "flatten":false,
            "filter":[{"type":"service_worker"},{"type":"worker"},{"exclude":true}]
        })",
                                   JSON_PARSER_RFC);
        host->ExecuteDevToolsMethod(0, "Target.setAutoAttach", params->GetDictionary());
        return observer;
    }

    void OnDevToolsEvent(CefRefPtr<CefBrowser> browser, const CefString &method, const void *data,
                         size_t size) override {
        if (method == "Target.attachedToTarget") {
            auto params = CefParseJSON(data, size, JSON_PARSER_RFC);
            // Target.sendMessageToTarget can synchronously re-enter CEF's observer list.
            if (params && params->GetDictionary())
                CefPostTask(TID_UI,
                            base::BindOnce(&WorkerNotifications::install, browser, params->GetDictionary()));
        }
    }

    IMPLEMENT_REFCOUNTING(WorkerNotifications);
};
