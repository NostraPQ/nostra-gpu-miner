"""Packs the release archives the same way on every computer: fixed file order, fixed times, no owner names.

usage: python3 packaging/pack.py VERSION EPOCH WINDOWS_EXE LINUX_PROGRAM OUT_DIR
Writes OUT_DIR/nostra-gpu-miner-VERSION-windows-x64.zip, OUT_DIR/nostra-gpu-miner-VERSION-linux-x64.tar.gz and
OUT_DIR/SHA256SUMS (the two archives and the two programs inside them).
"""
import gzip, hashlib, io, os, sys, tarfile, time, zipfile

version, epoch, exe, program, out = sys.argv[1], int(sys.argv[2]), *sys.argv[3:6]
here = os.path.dirname(os.path.abspath(__file__))
top = os.path.dirname(here)
read = lambda path: open(path, "rb").read()
windows = f"nostra-gpu-miner-{version}-windows-x64"
linux = f"nostra-gpu-miner-{version}-linux-x64"
bat = read(os.path.join(here, "mine.bat")).replace(b"\r\n", b"\n").replace(b"\n", b"\r\n")  # Windows line endings
files = {
    windows: [("nostra-gpu-miner.exe", read(exe), 0o755), ("mine.bat", bat, 0o644),
              ("README.md", read(os.path.join(top, "README.md")), 0o644), ("LICENSE", read(os.path.join(top, "LICENSE")), 0o644)],
    linux: [("nostra-gpu-miner", read(program), 0o755),
            ("README.md", read(os.path.join(top, "README.md")), 0o644), ("LICENSE", read(os.path.join(top, "LICENSE")), 0o644)],
}
os.makedirs(out, exist_ok=True)

stamp = time.gmtime(epoch)[:6]
with zipfile.ZipFile(os.path.join(out, windows + ".zip"), "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
    for name, data, mode in sorted(files[windows]):
        info = zipfile.ZipInfo(f"{windows}/{name}", date_time=stamp)
        info.external_attr = (0o100000 | mode) << 16
        info.create_system = 3  # unix, so the modes above are kept
        info.compress_type = zipfile.ZIP_DEFLATED
        z.writestr(info, data)

raw = io.BytesIO()
with tarfile.open(fileobj=raw, mode="w", format=tarfile.USTAR_FORMAT) as t:
    folder = tarfile.TarInfo(linux)
    folder.type, folder.mode, folder.mtime = tarfile.DIRTYPE, 0o755, epoch
    t.addfile(folder)
    for name, data, mode in sorted(files[linux]):
        info = tarfile.TarInfo(f"{linux}/{name}")
        info.size, info.mode, info.mtime = len(data), mode, epoch
        t.addfile(info, io.BytesIO(data))
with open(os.path.join(out, linux + ".tar.gz"), "wb") as f:
    with gzip.GzipFile(filename="", mode="wb", compresslevel=9, fileobj=f, mtime=0) as g:
        g.write(raw.getvalue())

sha = lambda data: hashlib.sha256(data).hexdigest()
lines = [f"{sha(read(os.path.join(out, windows + '.zip')))}  {windows}.zip",
         f"{sha(read(os.path.join(out, linux + '.tar.gz')))}  {linux}.tar.gz",
         f"{sha(read(exe))}  {windows}/nostra-gpu-miner.exe",
         f"{sha(read(program))}  {linux}/nostra-gpu-miner"]
open(os.path.join(out, "SHA256SUMS"), "w").write("\n".join(lines) + "\n")
print("\n".join(lines))
