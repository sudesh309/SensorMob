#pragma once
typedef long atomic_t;
#define ATOMIC_INIT(v) (v)
static inline bool atomic_cas(atomic_t *t, long was, long now) { return __atomic_compare_exchange_n(t, &was, now, false, __ATOMIC_SEQ_CST, __ATOMIC_SEQ_CST); }
