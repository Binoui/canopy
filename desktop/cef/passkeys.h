#pragma once

#include "navigation.h"
#include "passkeys_script.h"
#include <limits>

class PasskeyRenderer final : public CefV8Handler {
    int serial_ = 0;
    int receiver_ = 0;
    CefRefPtr<CefV8Context> context_;
    CefRefPtr<CefV8Value> finish_;

    void cancel() {
        if (!receiver_)
            return;
        auto message = CefProcessMessage::Create("passkey");
        message->GetArgumentList()->SetInt(0, std::exchange(receiver_, 0));
        auto frame = context_->IsValid() ? context_->GetFrame() : nullptr;
        if (frame && frame->IsValid())
            frame->SendProcessMessage(PID_BROWSER, message);
    }

  public:
    void install(CefRefPtr<CefV8Context> context) {
        cancel();
        context_ = nullptr;
        finish_ = nullptr;
        CefRefPtr<CefV8Value> install;
        CefRefPtr<CefV8Exception> error;
        if (!context->Eval(passkeysScript, {}, 1, install, error) || !install->IsFunction())
            return;
        auto finish = install->ExecuteFunction(nullptr, {CefV8Value::CreateFunction("start", this),
                                                        CefV8Value::CreateFunction("cancel", this)});
        if (finish && finish->IsFunction()) {
            context_ = context;
            finish_ = finish;
        }
    }

    void release(CefRefPtr<CefV8Context> context) {
        if (context_ && context->IsSame(context_)) {
            cancel();
            context_ = nullptr;
            finish_ = nullptr;
        }
    }

    bool Execute(const CefString &name, CefRefPtr<CefV8Value>, const CefV8ValueList &args,
                 CefRefPtr<CefV8Value> &result, CefString &) override {
        auto context = CefV8Context::GetCurrentContext();
        if (!context_ || !context_->IsSame(context) || !context->GetFrame() || !context->GetFrame()->IsMain())
            return true;
        if (name == "cancel" && args.size() == 1 && args[0]->GetIntValue() == receiver_) {
            cancel();
        } else if (name == "start" && !receiver_ && args.size() == 2 && args[0]->IsString() &&
                   args[1]->IsString() && serial_ < std::numeric_limits<int>::max()) {
            auto message = CefProcessMessage::Create("passkey");
            auto data = message->GetArgumentList();
            data->SetInt(0, receiver_ = ++serial_);
            data->SetString(1, args[0]->GetStringValue());
            data->SetString(2, args[1]->GetStringValue());
            context->GetFrame()->SendProcessMessage(PID_BROWSER, message);
            result = CefV8Value::CreateInt(receiver_);
        }
        return true;
    }

    void receive(CefRefPtr<CefFrame> frame, CefRefPtr<CefListValue> data) {
        if (!receiver_ || receiver_ != data->GetInt(0) || !frame || !frame->IsMain() || !context_->IsValid() ||
            !context_->GetFrame() ||
            frame->GetIdentifier() != context_->GetFrame()->GetIdentifier() || !context_->Enter())
            return;
        auto context = context_;
        finish_->ExecuteFunction(nullptr, {CefV8Value::CreateInt(std::exchange(receiver_, 0)),
                                            CefV8Value::CreateString(data->GetString(1))});
        context->Exit();
    }

    IMPLEMENT_REFCOUNTING(PasskeyRenderer);
};

class Passkeys final : public CefBaseRefCounted {
    enum class Phase { Frame, Policy, Provider };
    struct Request {
        int document, id, receiver;
        CefRefPtr<CefFrame> frame;
        std::string origin, operation;
        CefString options;
        Phase phase = Phase::Frame;
        int method = 0;
    };
    std::optional<Request> pending_;

    static void send(CefRefPtr<CefFrame> frame, int receiver, const std::string &response = {}) {
        if (!frame->IsValid())
            return;
        auto message = CefProcessMessage::Create("passkey");
        auto data = message->GetArgumentList();
        data->SetInt(0, receiver);
        data->SetString(1, response);
        frame->SendProcessMessage(PID_RENDERER, message);
    }

    static std::string site(CefRefPtr<CefBrowser> browser, CefRefPtr<CefFrame> frame) {
        auto main = browser->GetMainFrame();
        CefURLParts parts;
        if (!frame->IsValid() || !frame->IsMain() || !frame->IsFocused() || !main || browser->IsPopup() ||
            frame->GetIdentifier().empty() || frame->GetIdentifier() != main->GetIdentifier() ||
            !CefParseURL(main->GetURL(), parts))
            return {};
        auto origin = CefString(&parts.origin).ToString();
        if (origin.ends_with('/'))
            origin.pop_back();
        return origin.starts_with("https://") || origin.starts_with("http://") ? origin : "";
    }

    void finish(const std::string &response = {}) {
        auto request = std::exchange(pending_, std::nullopt);
        if (!request)
            return;
        send(request->frame, request->receiver, response);
        if (request->phase == Phase::Provider) {
            auto event = CefDictionaryValue::Create();
            event->SetString("event", "passkeyend");
            event->SetInt("document", request->document);
            event->SetInt("id", request->id);
            SendEvent(event);
        }
    }

    void expire(int id) {
        if (pending_ && pending_->id == id)
            cancel();
    }

    bool current(CefRefPtr<CefBrowser> browser, int document) const {
        return pending_->document == document && pending_->origin == site(browser, pending_->frame);
    }

  public:
    void cancel() { finish(); }

    void request(CefRefPtr<CefBrowser> browser, int document, CefRefPtr<CefFrame> frame,
                 CefRefPtr<CefListValue> data) {
        if (!frame || !frame->IsMain() || !data->GetSize() || data->GetType(0) != VTYPE_INT || data->GetInt(0) <= 0)
            return;
        const int receiver = data->GetInt(0);
        if (data->GetSize() == 1) {
            if (pending_ && pending_->receiver == receiver &&
                frame->GetIdentifier() == pending_->frame->GetIdentifier())
                cancel();
            return;
        }
        if (data->GetSize() != 3 || data->GetType(1) != VTYPE_STRING || data->GetType(2) != VTYPE_STRING)
            return send(frame, receiver);
        static int next = 0;
        auto origin = site(browser, frame);
        auto op = data->GetString(1).ToString();
        auto options = data->GetString(2);
        if (!document || origin.empty() || pending_ || options.empty() ||
            options.length() > 65536 || (op != "get" && op != "create") || next == std::numeric_limits<int>::max())
            return send(frame, receiver);
        pending_ = Request{document, ++next, receiver, frame, origin, op, options};
        pending_->method = browser->GetHost()->ExecuteDevToolsMethod(0, "Page.getFrameTree", nullptr);
        if (!pending_->method)
            return cancel();
        CefPostDelayedTask(TID_UI, base::BindOnce(&Passkeys::expire, CefRefPtr<Passkeys>(this), next), 122000);
    }

    void inspect(CefRefPtr<CefBrowser> browser, int document, int id, bool ok, const void *data, size_t size) {
        if (!pending_ || !id || pending_->method != id)
            return;
        auto value = ok ? CefParseJSON(data, size, JSON_PARSER_RFC) : nullptr;
        auto reply = value ? value->GetDictionary() : nullptr;
        if (!reply || !current(browser, document))
            return cancel();
        auto &request = *pending_;
        if (request.phase == Phase::Frame) {
            auto tree = reply->GetDictionary("frameTree");
            auto frame = tree ? tree->GetDictionary("frame") : nullptr;
            if (!frame || frame->HasKey("unreachableUrl") || frame->GetString("securityOrigin") != request.origin ||
                (frame->GetString("secureContextType") != "Secure" && frame->GetString("secureContextType") != "SecureLocalhost"))
                return cancel();
            auto params = CefDictionaryValue::Create();
            params->SetString("frameId", frame->GetString("id"));
            request.phase = Phase::Policy;
            request.method = browser->GetHost()->ExecuteDevToolsMethod(0, "Page.getPermissionsPolicyState", params);
            if (!request.method)
                cancel();
            return;
        }
        auto states = reply->GetList("states");
        for (size_t i = 0; states && i < states->GetSize(); ++i) {
            auto state = states->GetDictionary(i);
            if (!state || state->GetString("feature") != "publickey-credentials-" + request.operation)
                continue;
            if (!state->GetBool("allowed"))
                break;
            request.phase = Phase::Provider;
            request.method = 0;
            auto event = CefDictionaryValue::Create();
            event->SetString("event", "passkey");
            event->SetInt("document", document);
            event->SetInt("id", request.id);
            event->SetString("origin", request.origin);
            event->SetString("operation", request.operation);
            event->SetString("options", request.options);
            return SendEvent(event);
        }
        cancel();
    }

    void reply(CefRefPtr<CefBrowser> browser, int current_document, int document, int id, std::string_view input) {
        if (!pending_ || pending_->phase != Phase::Provider || pending_->id != id || pending_->document != document)
            return;
        if (!current(browser, current_document) || input.size() > 65536 || input == "cancel")
            return cancel();
        finish(std::string(input));
    }

    IMPLEMENT_REFCOUNTING(Passkeys);
};
