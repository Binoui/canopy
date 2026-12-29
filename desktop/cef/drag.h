#pragma once

#include "include/internal/cef_types.h"
#include <optional>
#include <string>
#include <string_view>

inline const char *DragOutcome(std::optional<cef_drag_operations_mask_t> operation, bool submitted) {
    if (!operation)
        return submitted ? "unconfirmed" : "cancelled";
    return *operation == DRAG_OPERATION_NONE ? "rejected" : "dropped";
}

struct FileDelivery {
    std::string first_path;
    int response = 0;

    bool matches(cef_window_open_disposition_t disposition, std::string_view path) const {
        return disposition == CEF_WOD_NEW_FOREGROUND_TAB && path == first_path;
    }
};

class DragTarget {
    using Operation = cef_drag_operations_mask_t;
    enum class Phase { Outside, DeferredHover, DeferredRelease, Hover, Released };
    Phase phase_ = Phase::Outside;
    unsigned pending_ = 0;

  public:
    Operation allowed;

    explicit DragTarget(Operation operations = DRAG_OPERATION_NONE) : allowed(operations) {}

    bool entered() const { return phase_ == Phase::Hover || phase_ == Phase::Released; }
    bool released() const { return phase_ == Phase::Released || phase_ == Phase::DeferredRelease; }
    bool deferred() const { return phase_ == Phase::DeferredHover || phase_ == Phase::DeferredRelease; }

    bool defer(bool release) {
        if (entered() || !pending_)
            return false;
        phase_ = release ? Phase::DeferredRelease : Phase::DeferredHover;
        return true;
    }

    bool enter() {
        if (entered())
            return false;
        phase_ = Phase::Hover;
        ++pending_;
        return true;
    }

    void leave() { phase_ = Phase::Outside; }

    void over(bool release) {
        ++pending_;
        if (release)
            phase_ = Phase::Released;
    }

    bool pending() const { return pending_ != 0; }

    std::optional<Operation> feedback(Operation op) {
        if (!pending_ || --pending_ || phase_ != Phase::Released)
            return {};
        if ((op == DRAG_OPERATION_COPY || op == DRAG_OPERATION_LINK || op == DRAG_OPERATION_MOVE) && (op & allowed))
            return op;
        return DRAG_OPERATION_NONE;
    }
};
