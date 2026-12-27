#pragma once

#include "navigation.h"

class Dialogs {
    struct Request {
        int document, id, navigation;
        CefRefPtr<CefJSDialogCallback> callback;
    };
    std::optional<Request> pending_;

    static CefString bounded(const CefString &text) {
        size_t end = std::min<size_t>(text.length(), 4096);
        if (end && text.c_str()[end - 1] >= 0xd800 && text.c_str()[end - 1] <= 0xdbff)
            --end;
        return CefString(text.c_str(), end, true);
    }

    void finish(bool accept, const CefString &text) {
        auto request = std::exchange(pending_, std::nullopt);
        if (!request)
            return;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "dialogend");
        event->SetInt("document", request->document);
        event->SetInt("id", request->id);
        SendEvent(event);
        request->callback->Continue(accept, text);
    }

  public:
    bool pending() const { return pending_.has_value(); }

    void open(int document, CefRefPtr<CefJSDialogCallback> callback, const char *kind, const CefString &origin,
              const CefString &message, const CefString &initial, bool reload = false, int navigation = 0) {
        static int next_id = 0;
        pending_ = Request{document, ++next_id, navigation, callback};
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "dialog");
        event->SetInt("document", document);
        event->SetInt("id", pending_->id);
        event->SetString("origin", origin);
        event->SetString("kind", kind);
        event->SetString("message", bounded(message));
        event->SetString("default", bounded(initial));
        event->SetBool("reload", reload);
        SendEvent(event);
    }

    void cancel() { finish(false, {}); }

    void reply(int document, int id, std::string_view input, Navigation &navigation) {
        if (!pending_ || pending_->document != document || pending_->id != id)
            return;
        if (input.starts_with("accept ")) {
            input.remove_prefix(7);
            auto text = CefParseJSON(input.data(), input.size(), JSON_PARSER_RFC);
            if (text && text->GetType() == VTYPE_STRING)
                return finish(true, bounded(text->GetString()));
        }
        if (pending_->navigation)
            navigation.stay(pending_->navigation);
        cancel();
    }
};
