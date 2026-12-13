from ctypes import CDLL, POINTER, c_int32, c_int64, c_size_t
from pathlib import Path

_native = CDLL(str(Path(__file__).with_name("iron_total.%EXT%"))).iron_solve
_native.argtypes = (POINTER(c_int32), c_size_t)
_native.restype = c_int64


def solve(xs):
    if not isinstance(xs, list) or len(xs) > 1024 or any(
        type(x) is not int or not -(2**31) <= x < 2**31 for x in xs
    ):
        raise ValueError("invalid")
    result = _native((c_int32 * max(1, len(xs)))(*xs), len(xs))
    if not -(2**31) <= result < 2**31:
        raise OverflowError("overflow")
    return result
