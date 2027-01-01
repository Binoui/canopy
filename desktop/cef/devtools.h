#pragma once

class DevTools final : public CefClient, public CefLifeSpanHandler, public CefRequestHandler,
                       public CefLoadHandler, public CefDisplayHandler, public CefDevToolsMessageObserver {
    CefRefPtr<Session> session_;
    CefRefPtr<CefBrowser> browser_;
    CefRefPtr<CefRegistration> observer_;
    CefSize viewport_;
    KeyCodes codes_;
    bool pressed_ = false;
    bool ready_ = false;

  public:
    const Inspection inspection;
    const int frontend = Navigation::next_document();
    bool closing = false;

    DevTools(Session &session, Inspection inspection) : session_(&session), inspection(inspection) {}

    static void Notify(Inspection inspection, int frontend) {
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "devtools");
        event->SetInt("request", inspection.request);
        event->SetInt("target", inspection.target);
        event->SetInt("frontend", frontend);
        SendEvent(event);
    }

    bool Current() const {
        auto page = session_->Focused();
        return !closing && session_->inspector_ == this && page && page->browser_ && !page->popup_ &&
               page->VisibleDocument() == inspection.target;
    }

    void Deactivate() {
        closing = true;
        observer_ = nullptr;
        auto page = session_->Focused();
        if (session_->inspector_ == this && page && page->browser_ &&
            page->navigation_.document() == inspection.target && page->AcceptsInput())
            page->browser_->GetHost()->SetFocus(true);
    }

    void Close() {
        if (closing)
            return;
        Deactivate();
        if (browser_)
            browser_->GetHost()->CloseBrowser(true);
    }

    void Start(CefBrowserHost &host) {
        CefWindowInfo window;
        CefBrowserSettings settings;
        host.ShowDevTools(window, this, settings, inspection.point);
        if (!browser_ && session_->inspector_ == this) {
            CefPostDelayedTask(TID_UI, base::BindOnce([](CefRefPtr<DevTools> tools) {
                if (!tools->browser_ && tools->session_->inspector_ == tools) {
                    tools->Finish();
                }
            }, CefRefPtr<DevTools>(this)), 10000);
        }
    }

    void Finish() {
        if (session_->inspector_ != this)
            return;
        if (!closing)
            Deactivate();
        Notify(inspection, 0);
        auto keep_alive = std::exchange(session_->inspector_, nullptr);
        if (session_->reopen_) {
            // Let CEF detach the closing frontend before ShowDevTools opens the next one.
            CefPostTask(TID_UI, base::BindOnce([](CefRefPtr<Session> session) {
                if (auto next = std::exchange(session->reopen_, {}))
                    session->Inspect(*next);
            }, session_));
        }
    }

    CefRefPtr<CefLifeSpanHandler> GetLifeSpanHandler() override { return this; }
    CefRefPtr<CefDisplayHandler> GetDisplayHandler() override { return this; }
    CefRefPtr<CefLoadHandler> GetLoadHandler() override { return this; }
    CefRefPtr<CefRequestHandler> GetRequestHandler() override { return this; }

    bool OnConsoleMessage(CefRefPtr<CefBrowser>, cef_log_severity_t, const CefString &, const CefString &, int) override {
        return true;
    }

    void OnAfterCreated(CefRefPtr<CefBrowser> browser) override {
        ++session_->live;
        if (browser_ || session_->inspector_ != this) {
            browser->GetHost()->CloseBrowser(true);
            return;
        }
        browser_ = browser;
        if (closing)
            return browser->GetHost()->CloseBrowser(true);
        if (!Current())
            return Close();
        Notify(inspection, frontend);
        browser_->GetHost()->SetFocus(true);
    }

    void OnBeforeClose(CefRefPtr<CefBrowser> browser) override {
        if (browser_ && browser_->IsSame(browser)) {
            Finish();
            browser_ = nullptr;
        }
        if (--session_->live == 0)
            CefQuitMessageLoop();
    }

    void OnRenderProcessTerminated(CefRefPtr<CefBrowser> browser, TerminationStatus, int, const CefString &) override {
        if (browser_ && browser_->IsSame(browser))
            Close();
    }

    bool OnBeforeBrowse(CefRefPtr<CefBrowser>, CefRefPtr<CefFrame> frame, CefRefPtr<CefRequest> request,
                        bool, bool) override {
        return frame->IsMain() && !request->GetURL().ToString().starts_with("devtools://devtools/bundled/");
    }

    bool OnBeforePopup(CefRefPtr<CefBrowser>, CefRefPtr<CefFrame>, int, const CefString &, const CefString &,
                       WindowOpenDisposition, bool, const CefPopupFeatures &, CefWindowInfo &, CefRefPtr<CefClient> &,
                       CefBrowserSettings &, CefRefPtr<CefDictionaryValue> &, bool *) override {
        return true;
    }

    bool OnOpenURLFromTab(CefRefPtr<CefBrowser>, CefRefPtr<CefFrame>, const CefString &,
                          WindowOpenDisposition, bool) override {
        return true;
    }

  private:
    void Send(const char *method, CefRefPtr<CefDictionaryValue> params) {
        if (!browser_->GetHost()->ExecuteDevToolsMethod(0, method, params))
            Close();
    }

    void SetMetrics(bool start) {
        auto params = CefDictionaryValue::Create();
        params->SetInt("width", viewport_.width);
        params->SetInt("height", viewport_.height);
        params->SetDouble("deviceScaleFactor", 1);
        params->SetBool("mobile", false);
        Send("Emulation.setDeviceMetricsOverride", params);
        if (start && !closing) {
            auto cast = CefDictionaryValue::Create();
            cast->SetString("format", "png");
            Send("Page.startScreencast", cast);
        }
    }

    void OnLoadEnd(CefRefPtr<CefBrowser> browser, CefRefPtr<CefFrame> frame, int status) override {
        if (!browser_ || !browser_->IsSame(browser) || !frame->IsMain() || !Current())
            return;
        if (observer_ || status >= 400 || !frame->GetURL().ToString().starts_with("devtools://devtools/bundled/"))
            return Close();
        observer_ = browser->GetHost()->AddDevToolsMessageObserver(this);
        if (!observer_)
            return Close();
        if (!viewport_.IsEmpty())
            SetMetrics(true);
    }

  public:
    void Resize(const std::string &args) {
        CefSize size;
        if (!browser_ || !Current())
            return;
        if (sscanf(args.c_str(), "%d %d", &size.width, &size.height) != 2 || !ValidFrame(size.width, size.height) ||
            size_t(size.width) * size.height > 3840 * 2160)
            return Close();
        if (size == viewport_)
            return;
        const bool start = viewport_.IsEmpty();
        if (pressed_) {
            auto release = CefDictionaryValue::Create();
            release->SetString("type", "mouseReleased");
            release->SetString("button", "left");
            release->SetInt("x", -1);
            release->SetInt("y", -1);
            pressed_ = false;
            Send("Input.dispatchMouseEvent", release);
        }
        viewport_ = size;
        ready_ = false;
        if (observer_)
            SetMetrics(start);
    }

  private:
    // Both acknowledgement and teardown can re-enter CEF's observer list.
    void Fail() {
        CefPostTask(TID_UI, base::BindOnce(&DevTools::Close, CefRefPtr<DevTools>(this)));
    }

    void OnDevToolsMethodResult(CefRefPtr<CefBrowser>, int, bool ok, const void *, size_t) override {
        if (!ok && !closing)
            Fail();
    }

    void OnDevToolsAgentDetached(CefRefPtr<CefBrowser>) override {
        if (!closing)
            Fail();
    }

    void Acknowledge(int id) {
        if (!Current())
            return Close();
        auto ack = CefDictionaryValue::Create();
        ack->SetInt("sessionId", id);
        Send("Page.screencastFrameAck", ack);
    }

    void OnDevToolsEvent(CefRefPtr<CefBrowser> browser, const CefString &method, const void *data,
                         size_t size) override {
        if (method != "Page.screencastFrame" || !browser_ || !browser_->IsSame(browser) || closing)
            return;
        constexpr size_t max_screencast_event_bytes = 48 * 1024 * 1024;
        if (!Current() || size > max_screencast_event_bytes)
            return Fail();
        auto value = CefParseJSON(data, size, JSON_PARSER_RFC);
        auto frame = value ? value->GetDictionary() : nullptr;
        if (!frame || frame->GetType("sessionId") != VTYPE_INT || frame->GetType("data") != VTYPE_STRING)
            return Fail();
        auto png = CefBase64Decode(frame->GetString("data"));
        if (!png || png->GetSize() < 24)
            return Fail();
        auto bytes = static_cast<const uint8_t *>(png->GetRawData());
        if (memcmp(bytes, "\x89PNG\r\n\x1a\n\0\0\0\rIHDR", 16))
            return Fail();
        auto dimension = [](const uint8_t *p) {
            return (uint32_t(p[0]) << 24) | (p[1] << 16) | (p[2] << 8) | p[3];
        };
        // Chrome can send the previous geometry while it applies the viewport change.
        if (dimension(bytes + 16) == uint32_t(viewport_.width) && dimension(bytes + 20) == uint32_t(viewport_.height)) {
            if (!Paint(*png))
                return Fail();
            ready_ = true;
        }
        CefPostTask(TID_UI, base::BindOnce(&DevTools::Acknowledge, CefRefPtr<DevTools>(this),
                                          frame->GetInt("sessionId")));
    }

    bool Paint(CefBinaryValue &png) {
        auto image = CefImage::CreateImage();
        if (!image->AddPNG(1, png.GetRawData(), png.GetSize()))
            return false;
        int width, height;
        auto pixels = image->GetAsBitmap(1, CEF_COLOR_TYPE_BGRA_8888, CEF_ALPHA_TYPE_PREMULTIPLIED, width, height);
        if (!pixels || width != viewport_.width || height != viewport_.height ||
            pixels->GetSize() != size_t(width) * height * 4)
            return false;
        using namespace std::chrono;
        const uint64_t stamp = duration_cast<microseconds>(system_clock::now().time_since_epoch()).count();
        const uint32_t header[] = {uint32_t(width), uint32_t(height), 9, uint32_t(frontend)};
        return fwrite(header, sizeof header, 1, stdout) == 1 && fwrite(&stamp, sizeof stamp, 1, stdout) == 1 &&
               fwrite(pixels->GetRawData(), pixels->GetSize(), 1, stdout) == 1 && !fflush(stdout);
    }

    static int Modifiers(unsigned flags) {
        return (flags & EVENTFLAG_ALT_DOWN ? 1 : 0) | (flags & EVENTFLAG_CONTROL_DOWN ? 2 : 0) |
               (flags & EVENTFLAG_COMMAND_DOWN ? 4 : 0) | (flags & EVENTFLAG_SHIFT_DOWN ? 8 : 0);
    }

    void Edit(const std::string &operation) {
        auto params = CefDictionaryValue::Create();
        unsigned flags, scalar;
        int offset = 0;
        if (operation.starts_with("layout ")) {
            auto layout = CefParseJSON(operation.substr(7), JSON_PARSER_RFC);
            if (layout && layout->GetType() == VTYPE_STRING)
                codes_.Layout(layout->GetString());
            return;
        }
        if (sscanf(operation.c_str(), "text %u %n", &flags, &offset) == 1 && offset) {
            auto text = CefParseJSON(operation.substr(offset), JSON_PARSER_RFC);
            if (text && text->GetType() == VTYPE_STRING) {
                params->SetString("text", text->GetString());
                Send("Input.insertText", params);
            }
            return;
        }
        if ((!operation.starts_with("down ") && !operation.starts_with("up ")) ||
            sscanf(operation.c_str(), "%*s %u %u %n", &flags, &scalar, &offset) != 2 || !offset)
            return;
        auto key = operation.substr(offset);
        static constexpr std::pair<std::string_view, int> named[] = {
            {"Enter", 13}, {"Tab", 9}, {"Escape", 27}, {"Backspace", 8}, {"Delete", 46},
            {"Home", 36}, {"End", 35}, {"ArrowLeft", 37}, {"ArrowUp", 38}, {"ArrowRight", 39}, {"ArrowDown", 40},
            {"Shift", 16}, {"Control", 17}, {"Alt", 18}, {"Meta", 91}, {"PageUp", 33}, {"PageDown", 34},
        };
        int code = 0;
        for (auto [name, vk] : named) {
            auto label = name.starts_with("Arrow") ? name.substr(5) : name;
            if (key.size() == label.size() && !strncasecmp(key.c_str(), label.data(), label.size())) {
                key = name;
                code = vk;
                break;
            }
        }
        if (scalar < 32 && key.size() == 1)
            scalar = static_cast<unsigned char>(key[0]);
        if (!code && scalar >= 32 && scalar <= 0x10ffff) {
            auto dom_key = CEF_DOM_KEY_UNICODE_FLAG | scalar;
            code = CefWindowsKeyCodeFromDomCodeAndKey(codes_.Code(dom_key), dom_key);
            if (scalar < 128)
                key = char(scalar);
        }
        const bool down = operation.starts_with("down ");
        params->SetString("type", down ? "rawKeyDown" : "keyUp");
        params->SetString("key", key);
        params->SetInt("windowsVirtualKeyCode", code);
        params->SetInt("modifiers", Modifiers(flags));
        params->SetBool("autoRepeat", down && (flags & CEF_EVENTFLAG_IS_REPEAT));
        Send("Input.dispatchKeyEvent", params);
    }

  public:
    void Input(const std::string &line) {
        int id, offset = 0;
        if (!ready_ || !Current() || sscanf(line.c_str(), "devtools-input %d %n", &id, &offset) != 1 ||
            id != frontend || !offset)
            return;
        const auto input = line.substr(offset);
        if (input.starts_with("edit "))
            return Edit(input.substr(5));
        char action[8];
        int x, y, value;
        unsigned modifiers;
        if (sscanf(input.c_str(), "%7s %d %d %d %u", action, &x, &y, &value, &modifiers) != 5)
            return;
        const std::string_view kind(action);
        auto params = CefDictionaryValue::Create();
        params->SetInt("x", x);
        params->SetInt("y", y);
        params->SetInt("modifiers", Modifiers(modifiers));
        if (kind == "scroll") {
            params->SetString("type", "mouseWheel");
            params->SetInt("deltaX", 0);
            params->SetDouble("deltaY", -double(value));
        } else if (kind == "move") {
            params->SetString("type", "mouseMoved");
        } else if (kind == "down" || kind == "up") {
            if (kind == "up" && !pressed_)
                return;
            pressed_ = kind == "down";
            params->SetString("type", pressed_ ? "mousePressed" : "mouseReleased");
            params->SetString("button", "left");
            params->SetInt("clickCount", std::clamp(value, 1, 3));
        } else {
            return;
        }
        params->SetInt("buttons", pressed_ ? 1 : 0);
        Send("Input.dispatchMouseEvent", params);
    }

    IMPLEMENT_REFCOUNTING(DevTools);
};

void Page::OnBeforeDevToolsPopup(CefRefPtr<CefBrowser> browser, CefWindowInfo &window, CefRefPtr<CefClient> &client,
                                 CefBrowserSettings &, CefRefPtr<CefDictionaryValue> &extra, bool *) {
    window = CefWindowInfo();
    window.bounds = CefRect(0, 0, Viewport{}.width, Viewport{}.height);
    extra = CefDictionaryValue::Create();
    // Never let an implicit popup inherit the source Page client.
    if (session_.inspector_ && browser_ && browser_->IsSame(browser) && session_.Focused() == this &&
        session_.inspector_->inspection.target == navigation_.document() &&
        (client == this || client == session_.inspector_))
        client = session_.inspector_;
    else
        client = new DevTools(session_, {0, 0, {}});
}

bool Session::Inspecting() const {
    return reopen_.has_value() || (inspector_ && !inspector_->closing);
}

void Session::Inspect(Inspection inspection) {
    auto page = Focused();
    if (private_session || !active || active->closing_ || active->popup_ || !page || !page->browser_ ||
        page->mode_ != Mode::Browser || page->VisibleDocument() != inspection.target ||
        page->passkeys_->prompting() || page->printing_->active() || inspection.point.x < 0 ||
        inspection.point.y < 0 || inspection.point.x >= page->viewport_.width ||
        inspection.point.y >= page->viewport_.height)
        return DevTools::Notify(inspection, 0);
    if (inspector_ && inspector_->closing) {
        reopen_ = inspection;
        return;
    }
    if (inspector_ || page->browser_->GetHost()->HasDevTools())
        return DevTools::Notify(inspection, 0);
    CefRefPtr<DevTools> tools = new DevTools(*this, inspection);
    inspector_ = tools;
    page->Blur();
    tools->Start(*page->browser_->GetHost());
}

void Session::CheckInspector() {
    if (inspector_ && !inspector_->Current())
        inspector_->Close();
    if (reopen_ && (!Focused() || Focused()->VisibleDocument() != reopen_->target))
        DevTools::Notify(*std::exchange(reopen_, {}), 0);
}

void Session::CloseInspector(int document) {
    if (reopen_ && reopen_->target == document)
        DevTools::Notify(*std::exchange(reopen_, {}), 0);
    if (inspector_ && inspector_->inspection.target == document)
        inspector_->Close();
}
