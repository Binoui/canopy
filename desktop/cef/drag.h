#pragma once

#include "include/internal/cef_types.h"
#include <optional>

class DragTarget {
    using Operation = cef_drag_operations_mask_t;
    enum class Phase { Outside, Hover, Released };
    Phase phase_ = Phase::Outside;
    unsigned pending_ = 0;

  public:
    const Operation allowed;

    explicit DragTarget(Operation operations) : allowed(operations) {}

    bool entered() const { return phase_ != Phase::Outside; }
    bool released() const { return phase_ == Phase::Released; }

    bool enter() {
        if (entered())
            return false;
        phase_ = Phase::Hover;
        pending_ = 1;
        return true;
    }

    void leave() {
        phase_ = Phase::Outside;
        pending_ = 0;
    }

    void over(bool release) {
        ++pending_;
        if (release)
            phase_ = Phase::Released;
    }

    std::optional<Operation> feedback(Operation op) {
        if (!pending_ || --pending_ || !released())
            return {};
        if ((op == DRAG_OPERATION_COPY || op == DRAG_OPERATION_LINK || op == DRAG_OPERATION_MOVE) && (op & allowed))
            return op;
        return DRAG_OPERATION_NONE;
    }
};
