#pragma once

#include "navigation.h"

#include <cerrno>
#include <chrono>
#include <fcntl.h>
#include <functional>
#include <sys/stat.h>
#include <unistd.h>

class Printing final : public CefBaseRefCounted {
    static constexpr int dpi = 300, max_edge = 200 * dpi, settle_ms = 10000;

    static std::string path(int id) { return "/tmp/probe/incoming/print-" + std::to_string(id); }

    class Job final : public CefPrintHandler, public CefDevToolsMessageObserver {
        enum class State { Preparing, Choosing, Rendering, Staging, Ended };

      public:
        explicit Job(CefRefPtr<Printing> owner) : owner_(owner) {}

        void OnPrintStart(CefRefPtr<CefBrowser>) override {
            owner_->requested_ = std::chrono::steady_clock::now();
        }

        void OnPrintSettings(CefRefPtr<CefBrowser>, CefRefPtr<CefPrintSettings> settings, bool defaults) override {
            if (!defaults)
                return;
            settings->SetDPI(dpi);
            settings->SetPrinterPrintableArea({2480, 3508}, {0, 0, 2480, 3508}, true);
        }

        bool OnPrintDialog(CefRefPtr<CefBrowser>, bool selection, CefRefPtr<CefPrintDialogCallback> callback) override {
            owner_->requested_ = {};
            const int document = owner_->active() || !owner_->allow ? 0 : owner_->allow();
            if (!document)
                return false;
            static int next_id = 0;
            id_ = ++next_id;
            document_ = document;
            state_ = State::Choosing;
            callback_ = callback;
            owner_->choosing_ = this;
            auto event = CefDictionaryValue::Create();
            event->SetString("event", "print");
            event->SetInt("document", document);
            event->SetInt("id", id_);
            event->SetBool("selection", selection);
            SendEvent(event);
            return true;
        }

        bool OnPrintJob(CefRefPtr<CefBrowser>, const CefString &, const CefString &pdf,
                        CefRefPtr<CefPrintJobCallback> callback) override {
            if (state_ != State::Rendering)
                return false;
            state_ = State::Staging;
            registration_ = nullptr;
            owner_->finished(this);
            return CefPostTask(TID_FILE_USER_VISIBLE,
                               base::BindOnce(&Job::Stage, CefRefPtr<Job>(this), pdf.ToString(), callback));
        }

        void OnPrintReset(CefRefPtr<CefBrowser>) override {
            if (state_ == State::Preparing)
                owner_->requested_ = {};
            Cancel();
            Fail(State::Rendering);
            Fail(State::Staging);
        }


        void Crashed() { Fail(State::Rendering); }

        void Cancel() {
            if (state_ != State::Choosing)
                return;
            CefRefPtr<Job> keep(this);
            End(false);
            std::exchange(callback_, nullptr)->Cancel();
        }

        // CEF does not report an invalid page range. Once the renderer answers again, a missing file is a failure.
        void OnDevToolsMethodResult(CefRefPtr<CefBrowser> browser, int method, bool, const void *, size_t) override {
            if (method == method_)
                Settle(browser);
        }

        void Settle(CefRefPtr<CefBrowser> browser) {
            if (std::exchange(settling_, true))
                return;
            registration_ = nullptr;
            CefPostDelayedTask(TID_UI, base::BindOnce(&Job::Expire, CefRefPtr<Job>(this), browser), settle_ms);
        }

        void Expire(CefRefPtr<CefBrowser> browser) {
            if (state_ != State::Rendering)
                return;
            End(true);
            // Chromium keeps the failed job and would stall the next print for a minute. Stopping releases it.
            if (browser->IsValid() && !browser->IsLoading())
                browser->StopLoad();
        }

        void Reply(CefRefPtr<CefBrowser> browser, int document, int id, std::string_view input) {
            if (state_ != State::Choosing || document != document_ || id != id_)
                return;
            auto settings = Settings(input);
            if (!settings)
                return Cancel();
            CefRefPtr<Job> keep(this);
            state_ = State::Rendering;
            owner_->choosing_ = nullptr;
            owner_->rendering_ = this;
            std::exchange(callback_, nullptr)->Continue(settings);
            auto host = browser->GetHost();
            registration_ = host->AddDevToolsMessageObserver(this);
            auto params = CefDictionaryValue::Create();
            params->SetString("expression", "0");
            method_ = host->ExecuteDevToolsMethod(0, "Runtime.evaluate", params);
            if (!method_)
                Settle(browser);
        }

      private:
        void Fail(State during) {
            if (state_ == during)
                End(true);
        }

        static CefRefPtr<CefPrintSettings> Settings(std::string_view input) {
            const auto value = CefParseJSON(input.data(), input.size(), JSON_PARSER_RFC);
            const auto reply = value ? value->GetDictionary() : nullptr;
            const auto paper = reply ? reply->GetList("paper") : nullptr;
            const auto area = reply ? reply->GetList("area") : nullptr;
            const auto pages = reply ? reply->GetList("pages") : nullptr;
            int box[6];
            if (!paper || !area || !pages || paper->GetSize() != 2 || area->GetSize() != 4)
                return nullptr;
            for (size_t i = 0; i < 6; ++i) {
                const auto &list = i < 2 ? paper : area;
                const size_t at = i < 2 ? i : i - 2;
                if (list->GetType(at) != VTYPE_INT)
                    return nullptr;
                box[i] = list->GetInt(at);
            }
            const auto [width, height, x, y, w, h] = box;
            if (width <= 0 || width > max_edge || height <= 0 || height > max_edge || x < 0 || y < 0 || w <= 0 ||
                h <= 0 || x > width - w || y > height - h)
                return nullptr;
            std::vector<CefRange> ranges;
            for (size_t i = 0; i < pages->GetSize(); ++i) {
                const auto range = pages->GetList(i);
                if (!range || range->GetSize() != 2 || range->GetType(0) != VTYPE_INT ||
                    range->GetType(1) != VTYPE_INT || range->GetInt(0) < 0 || range->GetInt(1) < range->GetInt(0))
                    return nullptr;
                ranges.emplace_back(range->GetInt(0), range->GetInt(1));
            }
            const bool selection = reply->GetBool("selection");
            if (selection && !ranges.empty())
                return nullptr;
            auto settings = CefPrintSettings::Create();
            settings->SetDPI(dpi);
            settings->SetOrientation(reply->GetBool("landscape"));
            settings->SetPrinterPrintableArea({width, height}, {x, y, w, h}, false);
            settings->SetPageRanges(ranges);
            settings->SetSelectionOnly(selection);
            settings->SetColorModel(COLOR_MODEL_COLOR);
            settings->SetCopies(1);
            return settings;
        }

        static int64_t Copy(const std::string &from, const std::string &to) {
            const int input = open(from.c_str(), O_RDONLY | O_NOFOLLOW | O_CLOEXEC);
            if (input < 0)
                return 0;
            const int output = open(to.c_str(), O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0600);
            int64_t total = 0;
            bool ok = output >= 0;
            std::vector<char> buffer(1 << 20);
            while (ok) {
                const auto count = read(input, buffer.data(), buffer.size());
                if (count < 0 && errno == EINTR)
                    continue;
                if (count <= 0) {
                    ok = count == 0;
                    break;
                }
                for (ssize_t done = 0; ok && done < count;) {
                    const auto wrote = write(output, buffer.data() + done, count - done);
                    if (wrote > 0)
                        done += wrote;
                    else
                        ok = wrote < 0 && errno == EINTR;
                }
                total += count;
            }
            close(input);
            if (output >= 0) {
                ok = !close(output) && ok;
                if (!ok)
                    unlink(to.c_str());
            }
            return ok ? total : 0;
        }

        void Stage(std::string pdf, CefRefPtr<CefPrintJobCallback> callback) {
            const auto size = Copy(pdf, path(id_));
            CefPostTask(TID_UI, base::BindOnce(&Job::Staged, CefRefPtr<Job>(this), size, callback));
        }

        void Staged(int64_t size, CefRefPtr<CefPrintJobCallback> callback) {
            if (state_ != State::Staging) {
                unlink(path(id_).c_str());
            } else if (!size) {
                End(true);
            } else {
                state_ = State::Ended;
                auto event = CefDictionaryValue::Create();
                event->SetString("event", "printfile");
                event->SetInt("id", id_);
                event->SetString("size", std::to_string(size));
                SendEvent(event);
            }
            callback->Continue();
        }

        void End(bool failed) {
            state_ = State::Ended;
            registration_ = nullptr;
            owner_->finished(this);
            auto event = CefDictionaryValue::Create();
            event->SetString("event", "printend");
            event->SetInt("id", id_);
            event->SetBool("failed", failed);
            SendEvent(event);
        }

        const CefRefPtr<Printing> owner_;
        CefRefPtr<CefPrintDialogCallback> callback_;
        CefRefPtr<CefRegistration> registration_;
        State state_ = State::Preparing;
        int document_ = 0, id_ = 0, method_ = 0;
        bool settling_ = false;
        IMPLEMENT_REFCOUNTING(Job);
    };

    void finished(Job *job) {
        if (choosing_ == job)
            choosing_ = nullptr;
        if (rendering_ == job)
            rendering_ = nullptr;
    }

    CefRefPtr<Job> choosing_, rendering_;
    std::optional<std::chrono::steady_clock::time_point> requested_;
    IMPLEMENT_REFCOUNTING(Printing);

  public:
    std::function<int()> allow;

    CefRefPtr<CefPrintHandler> handler() { return new Job(this); }

    bool choosing() const { return choosing_ != nullptr; }
    bool active() const { return choosing_ || rendering_; }

    void request(CefRefPtr<CefBrowserHost> host) {
        using namespace std::chrono_literals;
        const auto now = std::chrono::steady_clock::now();
        if (active() || (requested_ && now - *requested_ < 5s))
            return;
        requested_ = now;
        host->Print();
    }

    void cancel() {
        if (auto job = choosing_)
            job->Cancel();
    }

    void leave(CefRefPtr<CefBrowser> browser) {
        cancel();
        if (auto job = std::exchange(rendering_, nullptr))
            job->Settle(browser);
        requested_ = {};
    }

    void crashed() {
        cancel();
        if (auto job = rendering_)
            job->Crashed();
        requested_ = {};
    }

    void reply(CefRefPtr<CefBrowser> browser, int document, int id, std::string_view input) {
        if (auto job = choosing_)
            job->Reply(browser, document, id, input);
    }
};
