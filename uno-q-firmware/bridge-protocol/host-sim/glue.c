/* Fixed simulated board around the real firmware protocol code. */
#include "sb_bridge.h"
#include <math.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    sb_bridge b;
    uint64_t now_us;
    char out[256][SB_MAX_TEXT];
    unsigned head, tail;
    uint32_t rate[2];
    bool fail_config, fail_send;
} sim;

static const sb_sensor SENSORS[2] = {
    { 1, "sim adc", "voltage", "V", SB_SIMULATED, SB_F32, 1, 0.0f, 3.3f, 0.0008f, 1000000 },
    { 2, "sim imu", "accelerometer", "m/s^2", SB_SIMULATED, SB_I32, 3, NAN, NAN, NAN, 500000 },
};

static bool do_send(void *c, const char *t) {
    sim *s = c;
    if (s->fail_send || s->tail - s->head == 256) return false;
    strcpy(s->out[s->tail++ % 256], t);
    return true;
}
static uint64_t do_micros(void *c) { return ((sim *)c)->now_us; }
static uint8_t do_configure(void *c, uint8_t id, uint32_t mhz) {
    sim *s = c;
    if (s->fail_config) return SB_ERR_HARDWARE;
    s->rate[id - 1] = mhz;
    return SB_OK;
}

sim *sim_new(void) {
    sim *s = calloc(1, sizeof *s);
    sb_platform os = { s, do_send, do_micros, do_configure, 0 };
    s->now_us = 1000;
    sb_init(&s->b, &os);
    sb_add_sensor(&s->b, &SENSORS[0]);
    sb_add_sensor(&s->b, &SENSORS[1]);
    return s;
}
void sim_line(sim *s, uint32_t bytes_per_s) { s->b.os.line_bytes_per_s = bytes_per_s; }
void sim_free(sim *s) { free(s); }
void sim_advance(sim *s, uint64_t us) { s->now_us += us; sb_poll(&s->b); }
uint64_t sim_now(const sim *s) { return s->now_us; }
void sim_receive(sim *s, const char *t, size_t n) { sb_receive(&s->b, t, n); }
const char *sim_take(sim *s) { return s->head == s->tail ? NULL : s->out[s->head++ % 256]; }
uint32_t sim_rate(const sim *s, uint8_t id) { return s->rate[id - 1]; }
bool sim_linked(const sim *s) { return sb_is_linked(&s->b); }
void sim_fail(sim *s, bool config, bool send) { s->fail_config = config; s->fail_send = send; }
void sim_fault(sim *s, uint8_t id, uint8_t e) { sb_report_fault(&s->b, id, e); }
void sim_publish(sim *s, uint8_t id, float a, int32_t x, int32_t y, int32_t z) {
    sb_value v[3];
    if (id == 1) v[0].f32 = a;
    else { v[0].i32 = x; v[1].i32 = y; v[2].i32 = z; }
    sb_publish(&s->b, id, s->now_us, v);
}
