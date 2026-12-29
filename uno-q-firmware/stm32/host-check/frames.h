/* Reads and writes frames the simple way, to check the sketch from outside. */
#pragma once
#include <assert.h>
#include <vector>

static inline std::vector<uint8_t> decode(const std::string &t) {
    std::vector<uint8_t> o;
    uint32_t v = 0; int bits = 0;
    for (char c : t) {
        const char *k = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        const char *p = strchr(k, c);
        if (!p || !c) break;
        v = v << 6 | (uint32_t)(p - k); bits += 6;
        if (bits >= 8) { bits -= 8; o.push_back((uint8_t)(v >> bits)); }
    }
    return o;
}
static inline void to_mcu(uint8_t type, std::vector<uint8_t> payload) {
    static const char *k = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    std::vector<uint8_t> f = { SB_VERSION, type, 0, 0, 1, (uint8_t)payload.size() };
    f.insert(f.end(), payload.begin(), payload.end());
    uint32_t c = sb_crc32(f.data(), f.size());
    for (int i = 0; i < 4; i++) f.push_back((uint8_t)(c >> (8 * i)));
    std::string t;
    for (size_t i = 0; i < f.size(); i += 3) {
        uint32_t v = f[i] << 16 | (i + 1 < f.size() ? f[i + 1] << 8 : 0) | (i + 2 < f.size() ? f[i + 2] : 0);
        t += k[v >> 18]; t += k[v >> 12 & 63];
        t += i + 1 < f.size() ? k[v >> 6 & 63] : '=';
        t += i + 2 < f.size() ? k[v & 63] : '=';
    }
    Bridge.down(String(t.c_str()));
}
