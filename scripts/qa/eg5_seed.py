"""EG5: common seed traffic for the scenarios (loopback origin from eg5_origin.py)."""
from eg5lib import *  # noqa: F401,F403


def seed(port, host="localhost:18901"):
    b = "http://" + host
    req(port, "GET", b + "/api/v1/users/42")
    req(port, "PUT", b + "/api/v1/users/42", '{"role":"admin"}', ("Content-Type: application/json",))
    req(port, "DELETE", b + "/api/v1/users/42")
    req(port, "GET", b + "/api/v1/cart?id=3")
    req(port, "GET", b + "/search?q=a&page=1")
    req(port, "GET", b + "/search?q=b&page=2")
    req(port, "POST", b + "/login", "user=bob&id=9", ("Content-Type: application/x-www-form-urlencoded",))
    req(port, "GET", b + "/login")
    req(port, "GET", b + "/other?id=1", hdr=("Cookie: sid=abc123",))
    # a lower-case method sent as-is
    raw_proxy(port, b"get " + b.encode() + b"/x HTTP/1.1\r\nHost: " + host.encode() + b"\r\nConnection: close\r\n\r\n")
    raw_proxy(port, b"GET " + b.encode() + b"/x HTTP/1.1\r\nHost: " + host.encode() + b"\r\nConnection: close\r\n\r\n")
    raw_proxy(port, b"GET " + b.encode() + b"/x HTTP/1.1\r\nHost: " + host.encode() + b"\r\nConnection: close\r\n\r\n")
