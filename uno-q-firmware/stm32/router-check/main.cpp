/* Runs the unmodified sketch on a PC with Arduino's real RouterBridge library.
 * Only the pins, Zephyr and the serial driver are replaced; the values of the
 * inputs are generated. Prints the terminal for arduino-router's --serial-port.
 *
 * It shows that sketch, library and router understand each other. It does not
 * show how the microcontroller behaves or what it can sustain. */
#include <Arduino.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdlib.h>
#include <sys/ioctl.h>
#include <termios.h>

static int terminal = -1;
static double bytes_per_us;
static pthread_mutex_t line = PTHREAD_MUTEX_INITIALIZER;
static uint64_t free_at; /* when the last byte handed over leaves the wire */
static const uint64_t BUFFER = 1024;

static uint64_t now() {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec * 1000000ull + t.tv_nsec / 1000;
}
static const uint64_t started = now();
unsigned long micros() { return (uint32_t)(now() - started); }
unsigned long millis() { return (uint32_t)((now() - started) / 1000); }
void pinMode(pin_size_t, PinMode) {}
void delay(unsigned long ms) { usleep((useconds_t)ms * 1000); }
int analogRead(pin_size_t pin) { return (int)((millis() + 100 * (pin - A0)) % 1024); }
PinStatus digitalRead(pin_size_t) { return millis() / 500 % 2 ? HIGH : LOW; }

void PtySerial::begin(unsigned long baud) { bytes_per_us = baud / 10.0 / 1e6; }
int PtySerial::available() {
    struct pollfd p = { terminal, POLLIN, 0 };
    return poll(&p, 1, 0) == 1 && (p.revents & POLLIN);
}
int PtySerial::peek() { return -1; } /* the library does not use it */
int PtySerial::read() {
    uint8_t c;
    return available() && ::read(terminal, &c, 1) == 1 ? c : -1;
}
size_t PtySerial::write(const uint8_t *data, size_t size) {
    pthread_mutex_lock(&line);
    uint64_t t = now();
    if (free_at < t) free_at = t;
    free_at += (uint64_t)(size / bytes_per_us);
    /* Nobody at the other end: a real line loses the bytes, so do that. */
    if (::write(terminal, data, size) < 0 && errno != EAGAIN && errno != EIO) perror("terminal");
    pthread_mutex_unlock(&line);
    /* Like the driver, return once the rest fits into its buffer. */
    uint64_t in_buffer = (uint64_t)(BUFFER / bytes_per_us), left = free_at - t;
    if (left > in_buffer) usleep((useconds_t)(left - in_buffer));
    return size;
}
PtySerial Serial1;

void setup();
void loop();
void __loopHook();

int main() {
    terminal = posix_openpt(O_RDWR | O_NOCTTY | O_NONBLOCK);
    if (terminal < 0 || grantpt(terminal) || unlockpt(terminal)) return perror("pseudo terminal"), 1;
    /* Kept open so that the terminal survives a restart of the router. */
    int other = open(ptsname(terminal), O_RDWR | O_NOCTTY);
    struct termios raw;
    tcgetattr(other, &raw);
    cfmakeraw(&raw);
    tcsetattr(other, TCSANOW, &raw);
    puts(ptsname(terminal));
    fflush(stdout);
    setup();
    for (;;) {
        /* The router locks its port. A real port is free again once the router
         * has ended, but this one stays open here and would remain locked for
         * everyone except root. */
        ioctl(other, TIOCNXCL);
        loop();
        __loopHook();
    }
}
