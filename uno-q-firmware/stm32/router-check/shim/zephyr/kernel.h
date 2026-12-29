/* The few Zephyr calls used by Arduino's RouterBridge library, on POSIX
 * threads. Priorities, stack sizes and the board's timing are not modelled. */
#pragma once
#include <pthread.h>
#include <sched.h>
#include <stddef.h>
#include <stdint.h>
#include <time.h>
#include <unistd.h>

typedef int64_t k_timeout_t; /* milliseconds */
#define K_FOREVER ((k_timeout_t)-1)
#define K_NO_WAIT ((k_timeout_t)0)
#define K_MSEC(ms) ((k_timeout_t)(ms))

struct k_mutex { pthread_mutex_t m; }; /* recursive, like Zephyr's */
static inline int k_mutex_init(struct k_mutex *m) {
    pthread_mutexattr_t a;
    pthread_mutexattr_init(&a);
    pthread_mutexattr_settype(&a, PTHREAD_MUTEX_RECURSIVE);
    return pthread_mutex_init(&m->m, &a);
}
static inline int k_mutex_lock(struct k_mutex *m, k_timeout_t t) {
    if (t < 0) return pthread_mutex_lock(&m->m);
    struct timespec until;
    clock_gettime(CLOCK_REALTIME, &until);
    until.tv_nsec += (long)(t % 1000) * 1000000;
    until.tv_sec += t / 1000 + until.tv_nsec / 1000000000;
    until.tv_nsec %= 1000000000;
    return -pthread_mutex_timedlock(&m->m, &until);
}
static inline int k_mutex_unlock(struct k_mutex *m) { return pthread_mutex_unlock(&m->m); }

static inline int32_t k_msleep(int32_t ms) { usleep((useconds_t)ms * 1000); return 0; }
/* A short sleep: the library polls, which would keep this PC's cores busy. */
static inline void k_yield(void) { usleep(20); }

typedef char k_thread_stack_t;
struct k_thread { pthread_t id; void (*entry)(void *, void *, void *); void *p[3]; };
typedef struct k_thread *k_tid_t;
static inline k_thread_stack_t *k_thread_stack_alloc(size_t, int) { return nullptr; }
static inline void *k_thread_shim(void *v) {
    struct k_thread *t = (struct k_thread *)v;
    t->entry(t->p[0], t->p[1], t->p[2]);
    return nullptr;
}
static inline k_tid_t k_thread_create(struct k_thread *t, k_thread_stack_t *, size_t, void (*entry)(void *, void *, void *),
                                      void *a, void *b, void *c, int, uint32_t, k_timeout_t) {
    *t = { 0, entry, { a, b, c } };
    pthread_create(&t->id, nullptr, k_thread_shim, t);
    return t;
}
static inline int k_thread_name_set(k_tid_t, const char *) { return 0; }
