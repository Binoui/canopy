#pragma once

#include "include/cef_app.h"
#include "capture_script.h"

class CaptureRenderer final : public CefV8Handler {
    int serial_ = 0;
    int previous_document_ = 0;
    CefRefPtr<CefV8Context> context_;
    CefRefPtr<CefV8Value> receive_;

  public:
    void install(CefRefPtr<CefV8Context> context) {
        previous_document_ = serial_;
        context_ = nullptr;
        receive_ = nullptr;
        CefRefPtr<CefV8Value> install;
        CefRefPtr<CefV8Exception> error;
        if (!context->Eval(captureScript, {}, 1, install, error) || !install->IsFunction())
            return;
        auto receive = install->ExecuteFunction(nullptr, {CefV8Value::CreateFunction("capture", this),
                                                          CefV8Value::CreateFunction("capture-ack", this),
                                                          CefV8Value::CreateFunction("capture-stop", this),
                                                          CefV8Value::CreateFunction("capture-devices", this),
                                                          CefV8Value::CreateFunction("display", this),
                                                          CefV8Value::CreateFunction("display-ack", this),
                                                          CefV8Value::CreateFunction("display-stop", this)});
        if (receive && receive->IsFunction()) {
            receive_ = receive;
            context_ = context;
        }
    }

    void release(CefRefPtr<CefV8Context> context) {
        if (context_ && context->IsSame(context_)) {
            context_ = nullptr;
            receive_ = nullptr;
        }
    }

    bool Execute(const CefString &name, CefRefPtr<CefV8Value>, const CefV8ValueList &args,
                 CefRefPtr<CefV8Value> &result, CefString &) override {
        auto context = CefV8Context::GetCurrentContext();
        if (!context_ || !context->IsSame(context_) || !context->GetFrame()->IsMain())
            return false;
        auto message = CefProcessMessage::Create("permission");
        auto data = message->GetArgumentList();
        data->SetString(2, name);
        if ((name == "capture" && args.size() == 4) || (name == "capture-devices" && args.size() == 1)) {
            data->SetInt(0, ++serial_);
            data->SetString(1, args[0]->GetStringValue());
            if (name == "capture") {
                data->SetBool(3, args[1]->GetBoolValue());
                data->SetBool(4, args[2]->GetBoolValue());
                data->SetString(5, args[3]->GetStringValue());
            }
            result = CefV8Value::CreateInt(serial_);
        } else if (name == "display" && args.size() == 2) {
            data->SetInt(0, ++serial_);
            data->SetString(1, args[0]->GetStringValue());
            data->SetString(3, args[1]->GetStringValue());
            result = CefV8Value::CreateInt(serial_);
        } else if (args.size() == 2) {
            data->SetInt(0, args[0]->GetIntValue());
            data->SetBool(3, args[1]->GetBoolValue());
        } else {
            return false;
        }
        context->GetFrame()->SendProcessMessage(PID_BROWSER, message);
        return true;
    }

    bool receive(CefRefPtr<CefFrame> frame, CefRefPtr<CefListValue> data) {
        if (data->GetInt(0) <= previous_document_ || !context_ || !frame->IsMain() || !context_->IsValid() ||
            frame->GetIdentifier() != context_->GetFrame()->GetIdentifier() || !context_->Enter())
            return true;
        auto context = context_;
        CefV8ValueList args = {CefV8Value::CreateInt(data->GetInt(0)),
                               CefV8Value::CreateString(data->GetString(1)),
                               CefV8Value::CreateString(data->GetString(2))};
        if (data->GetSize() == 4) {
            auto bytes = data->GetBinary(3);
            args.push_back(CefV8Value::CreateArrayBufferWithCopy(const_cast<void *>(bytes->GetRawData()),
                                                                 bytes->GetSize()));
        }
        receive_->ExecuteFunction(nullptr, args);
        context->Exit();
        return true;
    }

    IMPLEMENT_REFCOUNTING(CaptureRenderer);
};
