"""Склеивает установщик: заглушка (exe) + сжатая программа + хвост из 24 байт."""
import struct
import sys
import zlib

stub, payload, out = sys.argv[1:4]
raw = open(payload, "rb").read()
c = zlib.compressobj(9, zlib.DEFLATED, -15)
z = c.compress(raw) + c.flush()
with open(out, "wb") as f:
    f.write(open(stub, "rb").read())
    f.write(z)
    f.write(struct.pack("<QQ", len(z), len(raw)))
    f.write(b"SCCPAYLD")
print(f"packed: app {len(raw)/1e6:.1f} MB -> {len(z)/1e6:.1f} MB, total {(len(z)+len(open(stub,'rb').read()))/1e6:.1f} MB")
