#pragma once

#include "navigation.h"
#include "passkeys_script.h"
#include <chrono>
#include <limits>

class PasskeyRenderer final : public CefV8Handler {
    inline static int serial_ = 0;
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
    void reset() {
        cancel();
        context_ = nullptr;
        finish_ = nullptr;
    }

    void install(CefRefPtr<CefV8Context> context) {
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
        if (context_ && context->IsSame(context_))
            reset();
    }

    bool Execute(const CefString &name, CefRefPtr<CefV8Value>, const CefV8ValueList &args,
                 CefRefPtr<CefV8Value> &result, CefString &) override {
        auto context = CefV8Context::GetCurrentContext();
        if (!context_ || !context_->IsValid() || !context_->IsSame(context) || !context->GetFrame() ||
            !context->GetFrame()->IsMain() || !context_->IsSame(context->GetFrame()->GetV8Context()))
            return true;
        if (name == "cancel" && args.size() == 1 && args[0]->GetIntValue() == receiver_) {
            cancel();
        } else if (name == "start" && !receiver_ && args.size() == 3 && args[0]->IsString() &&
                   args[1]->IsString() && args[2]->IsInt() && serial_ < std::numeric_limits<int>::max()) {
            auto message = CefProcessMessage::Create("passkey");
            auto data = message->GetArgumentList();
            data->SetInt(0, receiver_ = ++serial_);
            data->SetString(1, args[0]->GetStringValue());
            data->SetString(2, args[1]->GetStringValue());
            data->SetInt(3, args[2]->GetIntValue());
            context->GetFrame()->SendProcessMessage(PID_BROWSER, message);
            result = CefV8Value::CreateInt(receiver_);
        }
        return true;
    }

    void receive(CefRefPtr<CefFrame> frame, CefRefPtr<CefListValue> data) {
        if (!receiver_ || receiver_ != data->GetInt(0) || !frame || !frame->IsMain() || !context_->IsValid() ||
            !context_->GetFrame() || !context_->IsSame(frame->GetV8Context()) ||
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
    enum class Phase { Frame, Policy, Consent, Provider };
    struct Request {
        int document, id, receiver;
        CefRefPtr<CefFrame> frame;
        std::string origin, operation;
        CefString options;
        std::chrono::steady_clock::time_point deadline;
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
        if (request->phase == Phase::Consent || request->phase == Phase::Provider) {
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
        return pending_->document == document && std::chrono::steady_clock::now() < pending_->deadline &&
               pending_->origin == site(browser, pending_->frame);
    }

  public:
    bool prompting() const {
        return pending_ && (pending_->phase == Phase::Consent || pending_->phase == Phase::Provider);
    }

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
        if (data->GetSize() != 4 || data->GetType(1) != VTYPE_STRING ||
            data->GetType(2) != VTYPE_STRING || data->GetType(3) != VTYPE_INT)
            return send(frame, receiver);
        static int next = 0;
        auto origin = site(browser, frame);
        auto op = data->GetString(1).ToString();
        auto options = data->GetString(2);
        if (!document || origin.empty() || pending_ || options.empty() ||
            options.length() > 65536 || (op != "get" && op != "create") || next == std::numeric_limits<int>::max())
            return send(frame, receiver);
        const int timeout = std::clamp(data->GetInt(3), 1000, 120000);
        pending_ = Request{document, ++next, receiver, frame, origin, op, options,
                           std::chrono::steady_clock::now() + std::chrono::milliseconds(timeout)};
        CefPostDelayedTask(TID_UI, base::BindOnce(&Passkeys::expire, CefRefPtr<Passkeys>(this), next), timeout);
        query(browser, "Page.getFrameTree", nullptr);
    }

    void query(CefRefPtr<CefBrowser> browser, const char *name, CefRefPtr<CefDictionaryValue> params) {
        const auto id = pending_->id;
        pending_->method = 0;
        int method = browser->GetHost()->ExecuteDevToolsMethod(0, name, params);
        if (!pending_ || pending_->id != id)
            return;
        pending_->method = method;
        if (!method)
            cancel();
    }

    void inspect(CefRefPtr<CefBrowser> browser, int document, int id, bool ok, const void *data, size_t size) {
        if (!pending_ || !id || prompting())
            return;
        if (!pending_->method) {
            CefPostTask(TID_UI, base::BindOnce(&Passkeys::deferred, CefRefPtr<Passkeys>(this), browser, document,
                                               id, ok, ok ? std::string(static_cast<const char *>(data), size) : ""));
            return;
        }
        if (pending_->method != id)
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
            query(browser, "Page.getPermissionsPolicyState", params);
            return;
        }
        auto states = reply->GetList("states");
        for (size_t i = 0; states && i < states->GetSize(); ++i) {
            auto state = states->GetDictionary(i);
            if (!state || state->GetString("feature") != "publickey-credentials-" + request.operation)
                continue;
            if (!state->GetBool("allowed"))
                break;
            request.phase = Phase::Consent;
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

    void deferred(CefRefPtr<CefBrowser> browser, int document, int id, bool ok, const std::string &data) {
        inspect(browser, document, id, ok, data.data(), data.size());
    }

    void reply(CefRefPtr<CefBrowser> browser, int current_document, int document, int id, std::string_view input) {
        if (!prompting() || pending_->id != id || pending_->document != document)
            return;
        if (!current(browser, current_document) || input.size() > 65536 || input == "cancel")
            return cancel();
        if (pending_->phase == Phase::Consent) {
            if (input == "security")
                return finish("security");
            if (input != "approve")
                return cancel();
            pending_->phase = Phase::Provider;
            auto event = CefDictionaryValue::Create();
            event->SetString("event", "passkeyapproved");
            event->SetInt("document", document);
            event->SetInt("id", id);
            return SendEvent(event);
        }
        if (input.starts_with("{"))
            finish(std::string(input));
    }

    IMPLEMENT_REFCOUNTING(Passkeys);
};
