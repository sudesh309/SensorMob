// SensBridge external sensor producer. C++17, header only, Linux.
//
//   sensbridge::Producer p("my-driver");
//   p.add({"temp", "temperature", "Boiler", "degC", {"value"}},
//         [] { return std::vector<double>{read_my_hardware()}; });
//   p.run();
//
// Sensors are read only while someone wants their data. A read function may
// throw; the sensor is then reported as faulted until it works again. The
// connection is re-established automatically. Values are sent as f64.
#pragma once

#include <poll.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

#include <algorithm>
#include <atomic>
#include <cerrno>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <functional>
#include <stdexcept>
#include <string>
#include <system_error>
#include <thread>
#include <utility>
#include <vector>

namespace sensbridge {

inline constexpr const char* kDefaultSocket = "/run/sensbridge/producers.sock";

inline uint64_t boottime_ns() {
    timespec t{};
    clock_gettime(CLOCK_BOOTTIME, &t);
    return uint64_t(t.tv_sec) * 1000000000u + uint64_t(t.tv_nsec);
}

struct Sensor {
    std::string key, kind, name, unit;
    std::vector<std::string> channels{"value"};
    double max_rate_hz = 0;  // 0 = unknown
    bool simulated = false;  // must be true for generated values
};

// The daemon rejected this producer; reconnecting will not help.
struct BridgeError : std::runtime_error {
    using std::runtime_error::runtime_error;
};

class Producer {
public:
    using Read = std::function<std::vector<double>()>;

    explicit Producer(std::string name, std::string path = kDefaultSocket)
        : name_(std::move(name)), path_(std::move(path)) {}
    Producer(const Producer&) = delete;
    Producer& operator=(const Producer&) = delete;
    ~Producer() { close_socket(); }

    void add(Sensor s, Read read) { slots_.push_back({std::move(s), std::move(read)}); }
    // Async-signal-safe; also callable from another thread.
    void stop() { stop_ = true; }

    void run() {
        auto delay = std::chrono::milliseconds(500);
        while (!stop_) {
            try {
                connect_and_register();
                delay = std::chrono::milliseconds(500);
                while (!stop_) step();
                send("{\"type\":\"bye\"}");
            } catch (const std::system_error&) {
                std::this_thread::sleep_for(delay);
                delay = std::min(delay * 2, std::chrono::milliseconds(15000));
            }
            close_socket();
        }
    }

private:
    using Clock = std::chrono::steady_clock;
    struct Slot {
        Sensor info;
        Read read;
        Clock::duration period{0};  // 0 = not wanted
        Clock::time_point due{};
        bool faulted = false;
    };

    [[noreturn]] static void fail(const char* what) {
        throw std::system_error(errno ? errno : EPIPE, std::generic_category(), what);
    }

    static std::string quote(const std::string& s) {
        std::string o = "\"";
        for (unsigned char c : s) {
            char b[8];
            if (c == '"' || c == '\\') { o += '\\'; o += char(c); }
            else if (c < 0x20) { std::snprintf(b, sizeof b, "\\u%04x", c); o += b; }
            else o += char(c);
        }
        return o + '"';
    }
    static std::string number(double v) {
        if (!std::isfinite(v)) throw std::runtime_error("reading is not finite");
        char b[40];
        std::snprintf(b, sizeof b, "%.17g", v);
        return b;
    }

    void close_socket() {
        if (fd_ >= 0) ::close(fd_);
        fd_ = -1;
        in_.clear();
    }

    void send(std::string line) {
        line += '\n';
        for (size_t off = 0; off < line.size();) {
            ssize_t n = ::send(fd_, line.data() + off, line.size() - off, MSG_NOSIGNAL);
            if (n < 0 && errno == EINTR) continue;
            if (n <= 0) fail("send");
            off += size_t(n);
        }
    }

    void connect_and_register() {
        close_socket();
        sockaddr_un a{};
        a.sun_family = AF_UNIX;
        if (path_.size() >= sizeof a.sun_path) throw std::invalid_argument("socket path too long");
        std::copy(path_.begin(), path_.end(), a.sun_path);
        fd_ = ::socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
        if (fd_ < 0 || ::connect(fd_, reinterpret_cast<sockaddr*>(&a), sizeof a)) fail("connect");
        send("{\"type\":\"hello\",\"version\":1,\"name\":" + quote(name_) + "}");
        for (auto& s : slots_) {
            s.period = {};
            s.faulted = false;
            std::string m = "{\"type\":\"register\",\"data_type\":\"f64\",\"sensor\":" + quote(s.info.key) +
                            ",\"kind\":" + quote(s.info.kind) + ",\"name\":" + quote(s.info.name) +
                            ",\"unit\":" + quote(s.info.unit) + ",\"channels\":[";
            for (size_t i = 0; i < s.info.channels.size(); i++) m += (i ? "," : "") + quote(s.info.channels[i]);
            m += "]";
            if (s.info.max_rate_hz > 0) m += ",\"max_rate_hz\":" + number(s.info.max_rate_hz);
            if (s.info.simulated) m += ",\"simulated\":true";
            send(m + "}");
        }
    }

    void step() {
        auto wake = Clock::now() + std::chrono::milliseconds(500);
        for (auto& s : slots_)
            if (s.period.count()) wake = std::min(wake, s.due);
        auto ms = std::chrono::ceil<std::chrono::milliseconds>(wake - Clock::now()).count();
        pollfd p{fd_, POLLIN, 0};
        if (::poll(&p, 1, int(std::max<long long>(0, ms))) > 0) {
            char b[4096];
            ssize_t n = ::recv(fd_, b, sizeof b, 0);
            if (n == 0) errno = EPIPE;
            if (n <= 0 && errno != EINTR) fail("recv");
            if (n > 0) in_.append(b, size_t(n));
            for (size_t nl; (nl = in_.find('\n')) != std::string::npos; in_.erase(0, nl + 1)) handle(in_.substr(0, nl));
        }
        for (auto& s : slots_) {
            auto now = Clock::now();
            if (!s.period.count() || s.due > now) continue;
            s.due = std::max(s.due + s.period, now);  // skip missed slots
            read(s);
        }
    }

    void read(Slot& s) {
        std::string m;
        const std::string key = quote(s.info.key);
        try {
            uint64_t t = boottime_ns();
            auto v = s.read();
            t += (boottime_ns() - t) / 2;
            m = "{\"type\":\"data\",\"sensor\":" + key + ",\"t_ns\":" + std::to_string(t) + ",\"values\":[";
            for (size_t i = 0; i < v.size(); i++) m += (i ? "," : "") + number(v[i]);
            m += "]}";
        } catch (const std::exception& e) {
            if (!std::exchange(s.faulted, true))
                send("{\"type\":\"health\",\"sensor\":" + key + ",\"status\":\"faulted\",\"message\":" + quote(e.what()) + "}");
            return;
        }
        if (std::exchange(s.faulted, false)) send("{\"type\":\"health\",\"sensor\":" + key + ",\"status\":\"ok\"}");
        send(m);
    }

    // Finds "key": in the flat objects the daemon sends and returns what follows.
    // Keys never occur inside our own sensor names because names are matched
    // in their quoted, escaped form below.
    static const char* value(const std::string& m, const std::string& k) {
        size_t i = m.find("\"" + k + "\":");
        return i == std::string::npos ? "" : m.c_str() + i + k.size() + 3;
    }

    void handle(const std::string& m) {
        if (m.rfind("{\"type\":\"error\"", 0) == 0) {
            if (m.find("\"fatal\":true") != std::string::npos) throw BridgeError(m);
            std::fprintf(stderr, "sensbridge: %s\n", m.c_str());
        }
        if (m.rfind("{\"type\":\"configure\"", 0) != 0) return;
        for (auto& s : slots_) {
            const std::string prefix = "{\"type\":\"configure\",\"sensor\":" + quote(s.info.key) + ",";
            if (m.rfind(prefix, 0) != 0) continue;
            double hz = std::strtod(value(m.substr(prefix.size() - 1), "rate_hz"), nullptr);  // null -> 0
            s.period = hz > 0 ? std::chrono::duration_cast<Clock::duration>(std::chrono::duration<double>(1 / hz)) : Clock::duration{0};
            s.due = Clock::now();
        }
    }

    std::string name_, path_, in_;
    std::vector<Slot> slots_;
    int fd_ = -1;
    std::atomic<bool> stop_{false};
};

}  // namespace sensbridge
