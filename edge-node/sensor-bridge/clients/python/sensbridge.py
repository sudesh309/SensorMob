"""SensBridge external sensor producer. Python 3.9+, standard library only.

    from sensbridge import Producer, boottime_ns

    p = Producer("my-driver")
    t = p.add("temp", kind="temperature", name="Boiler", unit="degC",
              read=lambda: [read_my_hardware()], max_rate_hz=10)
    p.run()

Sensors are read only while someone wants their data. ``read`` may raise; the
sensor is then reported as faulted until it works again. The connection is
re-established automatically. Pass ``simulated=True`` for generated values.
"""

import json
import select
import socket
import time

DEFAULT_SOCKET = "/run/sensbridge/producers.sock"
VERSION = 1


def boottime_ns():
    """Clock expected in timestamps."""
    return time.clock_gettime_ns(time.CLOCK_BOOTTIME)


class BridgeError(Exception):
    """The daemon rejected this producer; reconnecting will not help."""


class _Sensor:
    def __init__(self, info, read):
        self.info, self.read = info, read
        self.period, self.due, self.faulted = None, 0.0, False


class Producer:
    def __init__(self, name, path=DEFAULT_SOCKET):
        self.name, self.path = name, path
        self._sensors = {}
        self._sock, self._buf, self._stop = None, b"", False

    def add(self, key, *, kind, name, unit, read=None, channels=("value",), data_type="f32",
            simulated=False, **optional):
        """Declare a sensor. Without ``read``, push values with :meth:`publish`."""
        if key in self._sensors:
            raise ValueError("duplicate sensor " + key)
        info = dict(type="register", sensor=key, kind=kind, name=name, unit=unit,
                    channels=list(channels), data_type=data_type, simulated=simulated, **optional)
        self._sensors[key] = _Sensor(info, read)
        return key

    def publish(self, key, values, t_ns=None, accuracy=None):
        """Send one reading taken at ``t_ns`` (boottime clock; now if omitted)."""
        m = dict(type="data", sensor=key, values=list(values), t_ns=boottime_ns() if t_ns is None else t_ns)
        if accuracy is not None:
            m["accuracy"] = accuracy
        self._send(m)

    def health(self, key, status, message=None):
        self._send(dict(type="health", sensor=key, status=status, message=message))

    def wanted_rate(self, key):
        """Requested rate in Hz, or None while nobody needs the sensor."""
        p = self._sensors[key].period
        return None if p is None else 1.0 / p

    def stop(self):
        self._stop = True

    def run(self):
        """Serve until :meth:`stop`; reconnects with backoff."""
        delay = 0.5
        while not self._stop:
            try:
                self._connect()
                delay = 0.5
                while not self._stop:
                    self.step()
                self._send(dict(type="bye"))
            except OSError:
                time.sleep(delay)
                delay = min(delay * 2, 15.0)
            finally:
                self._close()

    def _connect(self):
        self._close()
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self._sock, self._buf = s, b""
        s.settimeout(5)
        s.connect(self.path)
        self._send(dict(type="hello", version=VERSION, name=self.name))
        for x in self._sensors.values():
            x.period, x.faulted = None, False
            self._send(x.info)

    def _close(self):
        if self._sock:
            self._sock.close()
            self._sock = None

    def _send(self, m):
        if not self._sock:
            raise ConnectionError("not connected")
        self._sock.sendall(json.dumps(m, allow_nan=False).encode() + b"\n")

    def step(self):
        """One iteration: handle requests, then read the sensors that are due."""
        now = time.monotonic()
        polled = [x for x in self._sensors.values() if x.read and x.period]
        wait = max(0.0, min([x.due - now for x in polled] + [0.5]))
        if select.select([self._sock], [], [], wait)[0]:
            data = self._sock.recv(65536)
            if not data:
                raise ConnectionError("daemon closed the connection")
            *lines, self._buf = (self._buf + data).split(b"\n")
            for line in lines:
                self._handle(json.loads(line))
        now = time.monotonic()
        for key, x in self._sensors.items():
            if x.read and x.period and x.due <= now:
                # Skip missed slots instead of bunching up.
                x.due = max(x.due + x.period, now)
                self._read(key, x)

    def _read(self, key, x):
        try:
            before = boottime_ns()
            values = x.read()
            t = (before + boottime_ns()) // 2
        except Exception as e:  # a broken sensor must not stop the others
            if not x.faulted:
                x.faulted = True
                self.health(key, "faulted", str(e)[:200] or type(e).__name__)
            return
        if x.faulted:
            x.faulted = False
            self.health(key, "ok")
        self.publish(key, values, t)

    def _handle(self, m):
        if m["type"] == "configure":
            x = self._sensors[m["sensor"]]
            x.period = 1.0 / m["rate_hz"] if m["rate_hz"] else None
            x.due = time.monotonic()
        elif m["type"] == "error":
            if m["fatal"]:
                raise BridgeError(m["message"])
            print("sensbridge:", m["message"])
