/* SensBridge MPU <-> MCU bridge, microcontroller side.
 *
 * Portable C99: no heap, no OS, no Arduino dependency. The host test suite
 * compiles this exact file and runs it against the Linux implementation.
 * Wire format: docs/MCU_BRIDGE_PROTOCOL.md
 *
 * Not thread-safe: call every function from one context (e.g. loop()). */
#ifndef SB_BRIDGE_H
#define SB_BRIDGE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define SB_VERSION 1
#define SB_MAX_PAYLOAD 150
#define SB_HEADER 6
#define SB_MAX_FRAME (SB_HEADER + SB_MAX_PAYLOAD + 4)
/* base64 text including terminating NUL */
#define SB_MAX_TEXT ((SB_MAX_FRAME + 2) / 3 * 4 + 1)

#ifndef SB_MAX_SENSORS
#define SB_MAX_SENSORS 16
#endif
#ifndef SB_MAX_CHANNELS
#define SB_MAX_CHANNELS 6
#endif

enum sb_method { SB_ADC = 0, SB_GPIO = 1, SB_I2C = 2, SB_SPI = 3, SB_SIMULATED = 4 };
enum sb_dtype { SB_F32 = 0, SB_I32 = 1 };
enum sb_error { SB_OK = 0, SB_ERR_UNKNOWN_SENSOR = 1, SB_ERR_RATE = 2, SB_ERR_HARDWARE = 3 };

typedef struct {
    uint8_t id;            /* 1..255, unique */
    const char *name;      /* at most 24 bytes used */
    const char *kind;      /* "voltage", "temperature", ... at most 20 bytes */
    const char *unit;      /* at most 12 bytes */
    uint8_t method;        /* enum sb_method */
    uint8_t dtype;         /* enum sb_dtype */
    uint8_t channels;      /* 1..SB_MAX_CHANNELS */
    float range_min, range_max, resolution; /* NAN when unknown */
    uint32_t max_rate_mhz; /* millihertz */
} sb_sensor;

typedef union {
    float f32;
    int32_t i32;
} sb_value;

typedef struct {
    void *ctx;
    /* Send one NUL-terminated text frame. Return false if it could not be
     * handed over; the frame then counts as lost. */
    bool (*send)(void *ctx, const char *text);
    /* Monotonic microseconds since boot; must not wrap. */
    uint64_t (*micros)(void *ctx);
    /* Apply a new rate (0 = stop). Return SB_OK or an sb_error. */
    uint8_t (*configure)(void *ctx, uint8_t sensor_id, uint32_t rate_mhz);
    /* What the serial line carries, or 0 if it does not matter. With many
     * readings per second they are sent in larger groups to fit. */
    uint32_t line_bytes_per_s;
} sb_platform;

typedef struct {
    const sb_sensor *info;
    bool announced;         /* acknowledged by the MPU */
    uint32_t next_seq;      /* sequence number of the next sample */
    uint8_t fault;          /* last reported sb_error */
    uint32_t rate_mhz;      /* as configured by the MPU */
    /* samples waiting to be sent together */
    uint8_t pending;
    uint32_t first_seq;
    uint64_t first_us;
    uint8_t data[SB_MAX_PAYLOAD - 16];
    uint16_t data_len;
} sb_slot;

typedef struct {
    sb_platform os;
    uint16_t tx_seq;
    bool linked;            /* MPU answered since it was last lost */
    uint64_t last_rx_us, last_hello_us, last_health_us, last_info_us;
    uint8_t info_wait;      /* sensor whose announcement awaits its ack */
    uint16_t info_seq;
    uint32_t samples_dropped, frames_rejected;
    uint32_t batch_age_us;  /* longest wait for more samples */
    uint64_t line_free_us;  /* when everything sent so far has left */
    uint8_t count;
    sb_slot slots[SB_MAX_SENSORS];
} sb_bridge;

void sb_init(sb_bridge *b, const sb_platform *os);
/* `info` must stay valid. Returns false when full or invalid. */
bool sb_add_sensor(sb_bridge *b, const sb_sensor *info);
/* Queue one sample; `values` holds info->channels entries. While the MPU is
 * not reachable samples are counted as dropped, not stored. */
bool sb_publish(sb_bridge *b, uint8_t sensor_id, uint64_t t_us, const sb_value *values);
/* Count samples that could not be taken in time. */
void sb_skip(sb_bridge *b, uint32_t samples);
void sb_report_fault(sb_bridge *b, uint8_t sensor_id, uint8_t error);
/* Feed one received text frame. */
void sb_receive(sb_bridge *b, const char *text, size_t len);
/* Call often (every few ms): sends batches, hello, health, retries. */
void sb_poll(sb_bridge *b);
bool sb_is_linked(const sb_bridge *b);

/* Exposed for tests. */
uint32_t sb_crc32(const uint8_t *data, size_t len);

#ifdef __cplusplus
}
#endif
#endif
