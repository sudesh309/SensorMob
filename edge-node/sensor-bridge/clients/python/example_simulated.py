#!/usr/bin/env python3
"""Example producer with a SIMULATED sine-wave sensor. No hardware involved."""

import math
import sys
import time

from sensbridge import DEFAULT_SOCKET, Producer

if __name__ == "__main__":
    p = Producer("example-py", sys.argv[1] if len(sys.argv) > 1 else DEFAULT_SOCKET)
    p.add("sine", kind="voltage", name="Simulated sine", unit="V", simulated=True,
          read=lambda: [math.sin(time.monotonic())], max_rate_hz=100)
    p.run()
