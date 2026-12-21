#pragma once

#include "navigation.h"

class FileChooser {
    struct Request {
        int document, id;
        bool multiple;
        CefRefPtr<CefFileDialogCallback> callback;
    };
    std::optional<Request> pending_;

  public:
    void open(int document, cef_file_dialog_mode_t mode, CefRefPtr<CefFileDialogCallback> callback) {
        const bool multiple = mode == FILE_DIALOG_OPEN_MULTIPLE;
        if (!document || pending_ || (!multiple && mode != FILE_DIALOG_OPEN))
            return callback->Cancel();
        static int next_id = 0;
        pending_ = Request{document, ++next_id, multiple, callback};
        auto event = CefDictionaryValue::Create();
        event->SetString("event", "choosefiles");
        event->SetInt("document", document);
        event->SetInt("id", pending_->id);
        event->SetBool("multiple", multiple);
        SendEvent(event);
    }

    void cancel() {
        if (auto request = std::exchange(pending_, std::nullopt))
            request->callback->Cancel();
    }

    void reply(int document, int id, std::string_view json) {
        if (!pending_ || pending_->document != document || pending_->id != id)
            return;
        const auto value = CefParseJSON(json.data(), json.size(), JSON_PARSER_RFC);
        const auto list = value ? value->GetList() : nullptr;
        if (!list || !list->GetSize() || (!pending_->multiple && list->GetSize() != 1))
            return cancel();
        std::vector<CefString> paths;
        for (size_t i = 0; i < list->GetSize(); ++i) {
            if (list->GetType(i) != VTYPE_STRING || list->GetString(i).empty())
                return cancel();
            paths.push_back(list->GetString(i));
        }
        std::exchange(pending_, std::nullopt)->callback->Continue(paths);
    }
};
