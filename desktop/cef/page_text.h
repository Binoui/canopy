#pragma once

#include "navigation.h"
#include "page_text_script.h"

class PageText {
    int document_ = 0, request_ = 0;
    int frame_ = 0, world_ = 0, text_ = 0;

  public:
    void read(CefRefPtr<CefBrowser> browser, int document, int request) {
        document_ = document;
        request_ = request;
        world_ = text_ = 0;
        frame_ = browser->GetHost()->ExecuteDevToolsMethod(0, "Page.getFrameTree", nullptr);
    }

    bool result(CefRefPtr<CefBrowser> browser, const Navigation &navigation, int id, bool ok,
                const void *data, size_t size) {
        if (id != frame_ && id != world_ && id != text_)
            return false;
        if (!ok || !navigation.can_read(document_))
            return true;
        auto value = CefParseJSON(data, size, JSON_PARSER_RFC);
        auto reply = value ? value->GetDictionary() : nullptr;
        if (!reply)
            return true;
        auto params = CefDictionaryValue::Create();
        if (id == frame_) {
            auto tree = reply->GetDictionary("frameTree");
            auto frame = tree ? tree->GetDictionary("frame") : nullptr;
            if (frame && !frame->HasKey("unreachableUrl")) {
                params->SetString("frameId", frame->GetString("id"));
                params->SetString("worldName", "Canopy page text");
                world_ = browser->GetHost()->ExecuteDevToolsMethod(0, "Page.createIsolatedWorld", params);
            }
        } else if (id == world_) {
            if (int context = reply->GetInt("executionContextId")) {
                params->SetInt("contextId", context);
                params->SetString("expression", pageTextScript);
                params->SetBool("returnByValue", true);
                params->SetBool("silent", true);
                text_ = browser->GetHost()->ExecuteDevToolsMethod(0, "Runtime.evaluate", params);
            }
        } else if (auto result = reply->GetDictionary("result")) {
            if (auto capture = result->GetDictionary("value")) {
                auto event = CefDictionaryValue::Create();
                event->SetString("event", "pagetext");
                event->SetInt("document", document_);
                event->SetInt("request", request_);
                event->SetDictionary("capture", capture);
                SendEvent(event);
            }
        }
        return true;
    }
};
