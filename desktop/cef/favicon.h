#pragma once

#include "include/cef_browser.h"
#include "include/cef_parser.h"
#include "navigation.h"

class Favicon final : public CefDownloadImageCallback {
    const int document_;

  public:
    explicit Favicon(int document) : document_(document) {}

    void OnDownloadImageFinished(const CefString &, int status, CefRefPtr<CefImage> image) override {
        if (status != 200 || !image || image->IsEmpty())
            return;
        int width, height;
        auto bitmap = image->GetAsBitmap(1, CEF_COLOR_TYPE_BGRA_8888, CEF_ALPHA_TYPE_POSTMULTIPLIED, width, height);
        if (!bitmap || width < 1 || height < 1 || width > 64 || height > 64)
            return;
        std::vector<uint8_t> pixels(width * height * 4);
        if (bitmap->GetData(pixels.data(), pixels.size(), 0) != pixels.size())
            return;
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "favicon");
        event->SetInt("document", document_);
        event->SetInt("width", width);
        event->SetInt("height", height);
        event->SetString("bgra", CefBase64Encode(pixels.data(), pixels.size()));
        SendEvent(event);
    }

    IMPLEMENT_REFCOUNTING(Favicon);
};
