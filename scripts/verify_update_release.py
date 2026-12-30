"""核对本地候选、GitHub 正式版与旧客户端更新入口。只读，不启动下载的程序。"""
import argparse
import hashlib
import json
from pathlib import Path
import re
from urllib.parse import urlsplit
from urllib.request import Request, urlopen
from zipfile import BadZipFile, ZipFile

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey

if __package__:
    from .update_signer import embedded_public_hex
else:
    from update_signer import embedded_public_hex

RELEASES = "https://github.com/calmaria-cloud/javdb-desktop/releases"
LEGACY = "https://192.227.215.168:8447"
MAX_PACKAGE = 256 * 1024 * 1024
MAX_METADATA = 256 * 1024


def digest(stream, limit):
    hasher = hashlib.sha256()
    total = 0
    while chunk := stream.read(128 * 1024):
        total += len(chunk)
        if total > limit:
            raise ValueError("文件超过客户端大小限制")
        hasher.update(chunk)
    if not total:
        raise ValueError("空文件")
    return hasher.hexdigest()


def verify_local(folder, public_key):
    manifest = folder / "manifest.json"
    if manifest.stat().st_size > MAX_METADATA:
        raise ValueError("清单过大")
    m = json.loads(manifest.read_text(encoding="utf-8-sig"))
    version = m["version"]
    if not re.fullmatch(r"[0-9]{1,10}(?:\.[0-9]{1,10}){2}", version):
        raise ValueError("请使用三段式版本号")
    archive = f"javdb-desktop-v{version}-win64.zip"
    setup = f"javdb-desktop-v{version}-setup.exe"
    urls = {f"{RELEASES}/download/v{version}/{archive}"}
    if version == "1.0.0":
        urls.add(f"{LEGACY}/{archive}")
    if m["url"] not in urls:
        raise ValueError("签名地址必须对应本版发布附件")
    if len(m.get("notes", "").encode()) > 65536:
        raise ValueError("更新说明过长")
    fields = "\n".join((version, m["url"], m["sha256"]))
    public_key.verify(bytes.fromhex(m["sig"]), ("JAVDB-UPDATE-V1\n" + fields).encode())
    public_key.verify(bytes.fromhex(m["sig_v2"]),
                      ("JAVDB-UPDATE-V2\n" + fields + "\n" + m.get("notes", "")).encode())

    hashes = {}
    for name in (archive, setup, "manifest.json"):
        with (folder / name).open("rb") as src:
            hashes[name] = digest(src, MAX_PACKAGE)
    if m["sha256"] != hashes[archive]:
        raise ValueError("签名清单与便携包不一致")
    with ZipFile(folder / archive) as z:
        exe = [i for i in z.infolist() if i.filename == "javdb-desktop.exe"]
        if len(exe) != 1 or not 0 < exe[0].file_size <= MAX_PACKAGE:
            raise ValueError("便携包必须在根目录包含唯一的主程序")
        with z.open(exe[0]) as src:
            digest(src, exe[0].file_size)

    sums = folder / "SHA256SUMS.txt"
    if sums.stat().st_size > MAX_METADATA:
        raise ValueError("校验文件过大")
    raw = sums.read_bytes()
    lines = raw.decode("utf-8-sig").splitlines()
    if sorted(lines) != sorted(f"{sha}  {name}" for name, sha in hashes.items()):
        raise ValueError("校验文件与实际发布文件不一致")
    if (folder / f"SHA256SUMS-v{version}.txt").read_bytes() != raw:
        raise ValueError("两份校验文件不一致")
    hashes[sums.name] = hashlib.sha256(raw).hexdigest()
    return version, hashes, m["url"]


def public_hash(url):
    limit = MAX_METADATA if url.endswith((".json", ".txt")) else MAX_PACKAGE
    with urlopen(Request(url, headers={"User-Agent": "JavDB-Desktop-Release-Check"}), timeout=45) as r:
        if r.status != 200 or urlsplit(r.url).scheme != "https":
            raise ValueError("公开文件响应异常")
        return digest(r, limit)


def verify_channel(base, hashes):
    for name, expected in hashes.items():
        verify_url(f"{base}/{name}", expected)


def verify_url(url, expected):
    if public_hash(url) != expected:
        raise ValueError(f"公开文件与本地签名发行包不一致：{url}")
    print(f"OK {url}")


def verify_online(mode, hashes, signed_url):
    verify_channel(f"{RELEASES}/latest/download", hashes)
    if signed_url.startswith(RELEASES + "/"):
        # 核验清单精确指向的版本化 ZIP，不依赖 latest 的跳转行为。
        verify_url(signed_url, hashes[signed_url.rsplit("/", 1)[1]])
    elif mode == "github":
        print("首版清单指向兼容服务器。要验证实际下载地址，请使用 --online both。")
    if mode == "both":
        verify_channel(LEGACY, hashes)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--online", choices=["github", "both"], help="默认仅核对本地文件")
    args = parser.parse_args()
    try:
        key = Ed25519PublicKey.from_public_bytes(bytes.fromhex(embedded_public_hex()))
        version, hashes, signed_url = verify_local(args.folder, key)
        print(f"OK v{version} manifest + ZIP + installer + checksums")
        if args.online:
            verify_online(args.online, hashes, signed_url)
    except (ValueError, OSError, KeyError, TypeError, BadZipFile, InvalidSignature) as e:
        parser.exit(1, f"核验失败 {type(e).__name__} {e}\n")


if __name__ == "__main__":
    main()
