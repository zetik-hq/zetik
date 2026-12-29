"""Print free loopback ports for one run of an end-to-end stack, on one line.

Usage: free_ports.py COUNT

Docker could choose the ports itself, but it can give a container another port when it restarts,
and the tests restart containers while they run.
"""

from __future__ import annotations

import random
import socket
import sys

# Below the range where Linux takes the local ports of outgoing connections (32768 and up), so
# that no connection takes a port between this check and the start of its container.
PORTS = range(20000, 32768)


def free_ports(count: int) -> list[int]:
    """Return `count` different ports of 127.0.0.1 that nothing listens on.

    The order is random, so two runs that start together do not look at the same ports first.
    """
    found: list[int] = []
    for port in random.sample(PORTS, len(PORTS)):
        if len(found) == count:
            return found
        with socket.socket() as probe:
            try:
                probe.bind(("127.0.0.1", port))
            except OSError:
                continue
        found.append(port)
    raise SystemExit(f"ERROR: fewer than {count} free ports between {PORTS.start} and {PORTS.stop - 1}")


if __name__ == "__main__":
    print(*free_ports(int(sys.argv[1])))
