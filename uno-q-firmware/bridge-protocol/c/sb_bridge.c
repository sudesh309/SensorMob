#include "sb_bridge.h"

#include <string.h>

enum { T_HELLO = 1, T_SENSOR_INFO, T_SAMPLES, T_HEALTH, T_FAULT, T_TIME_RESP,
       T_WELCOME = 0x40, T_CONFIG, T_TIME_REQ, T_ACK = 0x80, T_NACK };
enum { FLAG_ACK = 1 };

#define LINK_TIMEOUT_US 3000000u
#define HELLO_EVERY_US 500000u
#define HEALTH_EVERY_US 1000000u
#define RETRY_US 200000u
#define BATCH_AGE_US 10000u
#define BATCH_AGE_MAX_US 250000u
#define SAMPLES_HEADER 16
/* On the wire: base64 of our headers and checksum, and the router's envelope. */
#define ENVELOPE_BYTES 11
#define FRAME_WIRE_BYTES ((SB_HEADER + SAMPLES_HEADER + 4) * 4 / 3 + 3 + ENVELOPE_BYTES)
/* Groups of several sensors that are due together follow each other at this
 * distance. Sending them at once would fill the serial driver's buffer, and
 * waiting for it delays the next readings. */
#define LINE_BACKLOG_US 40000u

uint32_t sb_crc32(const uint8_t *p, size_t n) {
    uint32_t c = 0xffffffffu;
    while (n--) {
        c ^= *p++;
        for (int i = 0; i < 8; i++) c = (c >> 1) ^ (0xedb88320u & (0u - (c & 1u)));
    }
    return ~c;
}

static uint8_t *put(uint8_t *p, uint64_t v, unsigned bytes) {
    while (bytes--) { *p++ = (uint8_t)v; v >>= 8; }
    return p;
}
static uint64_t get(const uint8_t *p, unsigned bytes) {
    uint64_t v = 0;
    while (bytes--) v = v << 8 | p[bytes];
    return v;
}
static uint8_t *put_f32(uint8_t *p, float f) {
    uint32_t u;
    memcpy(&u, &f, 4);
    return put(p, u, 4);
}
static uint8_t *put_str(uint8_t *p, const char *s, size_t max) {
    size_t n = strlen(s);
    if (n > max) n = max;
    *p++ = (uint8_t)n;
    memcpy(p, s, n);
    return p + n;
}

static const char B64[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

static void b64_encode(const uint8_t *in, size_t n, char *out) {
    for (size_t i = 0; i < n; i += 3) {
        uint32_t v = (uint32_t)in[i] << 16;
        if (i + 1 < n) v |= (uint32_t)in[i + 1] << 8;
        if (i + 2 < n) v |= in[i + 2];
        *out++ = B64[v >> 18];
        *out++ = B64[v >> 12 & 63];
        *out++ = i + 1 < n ? B64[v >> 6 & 63] : '=';
        *out++ = i + 2 < n ? B64[v & 63] : '=';
    }
    *out = 0;
}

static int b64_value(char c) {
    if (c >= 'A' && c <= 'Z') return c - 'A';
    if (c >= 'a' && c <= 'z') return c - 'a' + 26;
    if (c >= '0' && c <= '9') return c - '0' + 52;
    return c == '+' ? 62 : c == '/' ? 63 : -1;
}

/* Returns the decoded length, or 0 if malformed or too long. */
static size_t b64_decode(const char *in, size_t n, uint8_t *out, size_t cap) {
    if (n == 0 || n % 4) return 0;
    size_t pad = (in[n - 1] == '=') + (in[n - 1] == '=' && in[n - 2] == '=');
    size_t len = n / 4 * 3 - pad;
    if (len > cap) return 0;
    size_t o = 0;
    for (size_t i = 0; i < n; i += 4) {
        uint32_t v = 0;
        for (size_t k = 0; k < 4; k++) {
            int d = i + k >= n - pad ? 0 : b64_value(in[i + k]);
            if (d < 0) return 0;
            v = v << 6 | (uint32_t)d;
        }
        for (int k = 2; k >= 0 && o < len; k--) out[o++] = (uint8_t)(v >> (8 * k));
    }
    return len;
}

/* Sends header + payload + CRC. Returns the sequence number used. */
static uint16_t send_frame(sb_bridge *b, uint8_t type, uint8_t flags, const uint8_t *payload, uint8_t len, bool *ok) {
    uint8_t f[SB_MAX_FRAME];
    char text[SB_MAX_TEXT];
    uint16_t seq = b->tx_seq++;
    uint8_t *p = f;
    *p++ = SB_VERSION;
    *p++ = type;
    p = put(p, seq, 2);
    *p++ = flags;
    *p++ = len;
    if (len) memcpy(p, payload, len);
    p += len;
    p = put(p, sb_crc32(f, (size_t)(p - f)), 4);
    b64_encode(f, (size_t)(p - f), text);
    if (b->os.line_bytes_per_s) {
        uint64_t now = b->os.micros(b->os.ctx);
        if (b->line_free_us < now) b->line_free_us = now;
        b->line_free_us += (uint64_t)(strlen(text) + ENVELOPE_BYTES) * 1000000u / b->os.line_bytes_per_s;
    }
    bool sent = b->os.send(b->os.ctx, text);
    if (ok) *ok = sent;
    return seq;
}

static sb_slot *find(sb_bridge *b, uint8_t id) {
    for (uint8_t i = 0; i < b->count; i++)
        if (b->slots[i].info->id == id) return &b->slots[i];
    return NULL;
}

void sb_init(sb_bridge *b, const sb_platform *os) {
    memset(b, 0, sizeof *b);
    b->os = *os;
    b->batch_age_us = BATCH_AGE_US;
}

/* Every frame costs the same however many samples it holds. Wait only as long
 * as needed to stay below three quarters of the line; the rest is for control
 * messages and variation. */
static void adapt_batches(sb_bridge *b) {
    uint64_t samples = 0, frames = 0, budget = (uint64_t)b->os.line_bytes_per_s * 3 / 4;
    b->batch_age_us = BATCH_AGE_US;
    if (!budget) return;
    for (uint8_t i = 0; i < b->count; i++) {
        if (!b->slots[i].rate_mhz) continue;
        frames++;
        samples += (uint64_t)b->slots[i].rate_mhz * (4u + 4u * b->slots[i].info->channels) * 4 / 3;
    }
    samples /= 1000; /* bytes per second */
    uint64_t age = samples < budget ? frames * FRAME_WIRE_BYTES * 1000000u / (budget - samples) : BATCH_AGE_MAX_US;
    if (age > BATCH_AGE_US) b->batch_age_us = age < BATCH_AGE_MAX_US ? (uint32_t)age : BATCH_AGE_MAX_US;
}

bool sb_add_sensor(sb_bridge *b, const sb_sensor *s) {
    if (b->count >= SB_MAX_SENSORS || s->id == 0 || s->channels == 0 || s->channels > SB_MAX_CHANNELS || find(b, s->id))
        return false;
    b->slots[b->count].info = s;
    b->count++;
    return true;
}

bool sb_is_linked(const sb_bridge *b) { return b->linked; }

static void flush(sb_bridge *b, sb_slot *s) {
    uint8_t p[SB_MAX_PAYLOAD], *q = p;
    if (!s->pending) return;
    *q++ = s->info->id;
    *q++ = s->info->dtype;
    *q++ = s->info->channels;
    *q++ = s->pending;
    q = put(q, s->first_seq, 4);
    q = put(q, s->first_us, 8);
    memcpy(q, s->data, s->data_len);
    bool ok;
    send_frame(b, T_SAMPLES, 0, p, (uint8_t)(SAMPLES_HEADER + s->data_len), &ok);
    if (!ok) b->samples_dropped += s->pending;
    s->pending = 0;
    s->data_len = 0;
}

bool sb_publish(sb_bridge *b, uint8_t id, uint64_t t_us, const sb_value *v) {
    sb_slot *s = find(b, id);
    if (!s) return false;
    uint32_t seq = s->next_seq++; /* consumed even when dropped: gaps stay visible */
    if (!b->linked || !s->announced) {
        b->samples_dropped++;
        return false;
    }
    size_t need = 4u + 4u * s->info->channels;
    if (s->pending && (s->data_len + need > sizeof s->data || t_us < s->first_us || t_us - s->first_us > UINT32_MAX))
        flush(b, s);
    if (!s->pending) {
        s->first_seq = seq;
        s->first_us = t_us;
    }
    uint8_t *p = put(s->data + s->data_len, t_us - s->first_us, 4);
    for (uint8_t i = 0; i < s->info->channels; i++) {
        uint32_t u;
        memcpy(&u, &v[i], 4);
        p = put(p, u, 4);
    }
    s->data_len = (uint16_t)(s->data_len + need);
    s->pending++;
    return true;
}

void sb_skip(sb_bridge *b, uint32_t samples) { b->samples_dropped += samples; }

static void send_fault(sb_bridge *b, const sb_slot *s) {
    uint8_t p[2] = { s->info->id, s->fault };
    send_frame(b, T_FAULT, 0, p, 2, NULL);
}

void sb_report_fault(sb_bridge *b, uint8_t id, uint8_t error) {
    sb_slot *s = find(b, id);
    if (!s || s->fault == error) return;
    s->fault = error;
    if (b->linked) send_fault(b, s);
}

/* The uptime lets the MPU recognize a reset. */
static void send_hello(sb_bridge *b, uint64_t now) {
    uint8_t p[9];
    put(p, now, 8);
    p[8] = b->count;
    send_frame(b, T_HELLO, 0, p, 9, NULL);
}

static void send_info(sb_bridge *b, sb_slot *s) {
    uint8_t p[SB_MAX_PAYLOAD], *q = p;
    const sb_sensor *i = s->info;
    *q++ = i->id;
    *q++ = i->method;
    *q++ = i->dtype;
    *q++ = i->channels;
    q = put_f32(q, i->range_min);
    q = put_f32(q, i->range_max);
    q = put_f32(q, i->resolution);
    q = put(q, i->max_rate_mhz, 4);
    q = put_str(q, i->name, 24);
    q = put_str(q, i->kind, 20);
    q = put_str(q, i->unit, 12);
    b->info_wait = i->id;
    b->info_seq = send_frame(b, T_SENSOR_INFO, FLAG_ACK, p, (uint8_t)(q - p), NULL);
}

static void unlink_all(sb_bridge *b) {
    b->linked = false;
    b->info_wait = 0;
    for (uint8_t i = 0; i < b->count; i++) {
        b->samples_dropped += b->slots[i].pending;
        b->slots[i].announced = false;
        b->slots[i].pending = 0;
        b->slots[i].data_len = 0;
    }
}

void sb_receive(sb_bridge *b, const char *text, size_t n) {
    uint8_t f[SB_MAX_FRAME];
    size_t len = b64_decode(text, n, f, sizeof f);
    if (len < SB_HEADER + 4 || f[0] != SB_VERSION || (size_t)f[5] + SB_HEADER + 4 != len ||
        get(f + len - 4, 4) != sb_crc32(f, len - 4)) {
        b->frames_rejected++;
        return;
    }
    uint64_t now = b->os.micros(b->os.ctx);
    const uint8_t *p = f + SB_HEADER;
    uint8_t plen = f[5];
    b->last_rx_us = now;
    switch (f[1]) {
    case T_WELCOME: /* new or restarted MPU service: introduce everything */
        unlink_all(b);
        if (plen == 8 && get(p, 8) <= now) { /* echoes our hello */
            b->linked = true;
            b->last_health_us = 0;
        } else { /* the MPU does not know us: identify first */
            b->last_hello_us = 0;
        }
        break;
    case T_ACK:
        if (plen == 2 && b->info_wait && get(p, 2) == b->info_seq) {
            sb_slot *s = find(b, b->info_wait);
            b->info_wait = 0;
            if (s) {
                s->announced = true;
                if (s->fault) send_fault(b, s);
            }
        }
        break;
    case T_CONFIG: {
        uint8_t r[3];
        sb_slot *s = plen == 5 ? find(b, p[0]) : NULL;
        uint32_t rate = s ? (uint32_t)get(p + 1, 4) : 0;
        uint8_t err = s ? b->os.configure(b->os.ctx, p[0], rate) : SB_ERR_UNKNOWN_SENSOR;
        if (!err) {
            s->rate_mhz = rate;
            adapt_batches(b);
        }
        r[0] = f[2];
        r[1] = f[3];
        r[2] = err;
        send_frame(b, err ? T_NACK : T_ACK, 0, r, err ? 3 : 2, NULL);
        break;
    }
    case T_TIME_REQ:
        if (plen == 8) {
            uint8_t r[24];
            memcpy(r, p, 8);
            put(r + 8, now, 8);
            put(r + 16, b->os.micros(b->os.ctx), 8);
            send_frame(b, T_TIME_RESP, 0, r, 24, NULL);
        }
        break;
    default: /* newer message type: ignore */
        break;
    }
}

void sb_poll(sb_bridge *b) {
    uint64_t now = b->os.micros(b->os.ctx);
    if (b->linked && now - b->last_rx_us > LINK_TIMEOUT_US) unlink_all(b);
    if (!b->linked) {
        if (!b->last_hello_us || now - b->last_hello_us >= HELLO_EVERY_US) {
            b->last_hello_us = now ? now : 1;
            send_hello(b, now);
        }
        return;
    }
    if (!b->info_wait || now - b->last_info_us >= RETRY_US) {
        for (uint8_t i = 0; i < b->count; i++)
            if (!b->slots[i].announced) {
                b->last_info_us = now;
                send_info(b, &b->slots[i]);
                break;
            }
    }
    for (uint8_t i = 0; i < b->count; i++)
        if (b->slots[i].pending && now - b->slots[i].first_us >= b->batch_age_us && b->line_free_us <= now + LINE_BACKLOG_US)
            flush(b, &b->slots[i]);
    if (!b->last_health_us || now - b->last_health_us >= HEALTH_EVERY_US) {
        uint8_t p[16], *q = p;
        b->last_health_us = now ? now : 1;
        q = put(q, now, 8);
        q = put(q, b->samples_dropped, 4);
        put(q, b->frames_rejected, 4);
        send_frame(b, T_HEALTH, 0, p, 16, NULL);
    }
}
