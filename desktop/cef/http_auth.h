#pragma once

#include "navigation.h"
#include <functional>

class HttpAuth {
    struct Pending {
        int id;
        CefRefPtr<CefAuthCallback> callback;
        std::function<bool()> current;
    };
    std::optional<Pending> pending_;
    int next_id_ = 0;

    CefRefPtr<CefAuthCallback> take() {
        auto pending = std::exchange(pending_, std::nullopt);
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "authend");
        event->SetInt("id", pending->id);
        SendEvent(event);
        return pending->callback;
    }

  public:
    void reconcile() {
        if (pending_ && !pending_->current())
            take()->Cancel();
    }

    void open(int request, int document, bool proxy, const std::string &host, int port,
              CefRefPtr<CefAuthCallback> callback, std::function<bool()> current) {
        reconcile();
        if (pending_)
            return callback->Cancel();
        pending_ = Pending{++next_id_, callback, std::move(current)};
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "auth");
        event->SetInt("id", pending_->id);
        if (request)
            event->SetInt("request", request);
        else
            event->SetInt("document", document);
        event->SetBool("proxy", proxy);
        event->SetString("host", host);
        event->SetInt("port", port);
        SendEvent(event);
    }

    void reply(int id, std::string_view input) {
        if (!pending_ || pending_->id != id)
            return;
        const bool current = pending_->current();
        auto callback = take();
        if (current && input.starts_with("[")) {
            auto value = CefParseJSON(input.data(), input.size(), JSON_PARSER_RFC);
            auto pair = value ? value->GetList() : nullptr;
            if (pair && pair->GetSize() == 2 && pair->GetType(0) == VTYPE_STRING && pair->GetType(1) == VTYPE_STRING)
                return callback->Continue(pair->GetString(0), pair->GetString(1));
        }
        callback->Cancel();
    }
};
