#!/usr/bin/env python3
"""离线签署更新清单。旧版客户端验证 sig，新版另验覆盖更新说明的 sig_v2。

首次为自己的发行渠道初始化时运行 --generate，并把输出公钥嵌入客户端后再构建。
缺少私钥或公钥与客户端不匹配时终止，绝不自动更换信任根。
"""
import argparse
import json
import os
import pathlib
import re
import tempfile
from urllib.parse import urlsplit

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.serialization import Encoding, NoEncryption, PrivateFormat, PublicFormat


def key_path() -> pathlib.Path:
    return pathlib.Path.home() / ".javdb_keys" / "update_ed25519_secret.hex"


def public_hex(sk):
    return sk.public_key().public_bytes(Encoding.Raw, PublicFormat.Raw).hex()


def embedded_public_hex():
    source = pathlib.Path(__file__).resolve().parents[1] / "src" / "updater.rs"
    match = re.search(r'pub const UPDATE_PUBLIC_KEY_HEX: &str\s*=\s*"([0-9a-fA-F]{64})";',
                      source.read_text(encoding="utf-8"))
    if not match:
        raise ValueError("无法读取客户端内置更新公钥")
    return match.group(1).lower()


def generate_keypair(path):
    public = path.with_name("update_ed25519_public.hex")
    if path.exists() or public.exists():
        raise FileExistsError("已有更新密钥文件。为防止旧客户端失去更新能力，拒绝覆盖")
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    sk = Ed25519PrivateKey.generate()
    raw = sk.private_bytes(Encoding.Raw, PrivateFormat.Raw, NoEncryption())
    # 独占创建，避免多个构建任务在检查后争用同一个文件。
    with os.fdopen(os.open(path, os.O_CREAT | os.O_WRONLY | os.O_EXCL, 0o600), "w", encoding="ascii") as out:
        out.write(raw.hex())
    with public.open("x", encoding="ascii") as out:
        out.write(public_hex(sk))
    return public_hex(sk)


def read_key(path, expected):
    if not path.is_file():
        raise FileNotFoundError("缺少已有发布私钥。请恢复原密钥，首次初始化新渠道才使用 --generate")
    key = Ed25519PrivateKey.from_private_bytes(bytes.fromhex(path.read_text(encoding="ascii").strip()))
    if public_hex(key) != expected.lower():
        raise ValueError("签名密钥与客户端内置更新公钥不匹配")
    return key


def signed_manifest(values, key):
    if not isinstance(values, dict):
        raise ValueError("清单应为 JSON 对象")
    m = dict(values)
    for name in ("version", "url", "sha256"):
        if not isinstance(m.get(name), str):
            raise ValueError(f"缺少合法的 {name}")
        m[name] = m[name].strip()
    m["sha256"] = m["sha256"].lower()
    m.setdefault("notes", "")
    if not re.fullmatch(r"v?[0-9]{1,10}(?:\.[0-9]{1,10}){1,3}", m["version"]):
        raise ValueError("版本号应为 2 到 4 段数字")
    if not re.fullmatch(r"[a-f0-9]{64}", m["sha256"]):
        raise ValueError("必须提供完整 SHA-256")
    if not isinstance(m["notes"], str) or len(m["notes"].encode()) > 65536:
        raise ValueError("更新说明格式异常或超过上限")
    url = urlsplit(m["url"])
    if (url.scheme != "https" or not url.hostname or url.username is not None or url.password is not None
            or url.port == 0 or "#" in m["url"] or "\\" in m["url"]
            or any(ord(c) < 32 or c.isspace() for c in m["url"])):
        raise ValueError("请使用不含凭据的 HTTPS 下载地址")
    fields = "\n".join((m["version"], m["url"], m["sha256"]))
    m["sig"] = key.sign(("JAVDB-UPDATE-V1\n" + fields).encode()).hex()
    m["sig_v2"] = key.sign(("JAVDB-UPDATE-V2\n" + fields + "\n" + m["notes"]).encode()).hex()
    return m


def write_manifest(path, m):
    body = json.dumps(m, ensure_ascii=False, indent=2, allow_nan=False).encode("utf-8")
    if len(body) > 256 * 1024:
        raise ValueError("更新清单超过客户端大小限制")
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
        name = pathlib.Path(tmp.name)
        try:
            tmp.write(body)
            tmp.flush()
            os.fsync(tmp.fileno())
        except BaseException:
            tmp.close()
            name.unlink(missing_ok=True)
            raise
    try:
        os.replace(name, path)
    finally:
        name.unlink(missing_ok=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--generate", action="store_true", help="只初始化密钥对，不修改清单")
    ap.add_argument("--version")
    ap.add_argument("--url")
    ap.add_argument("--sha256")
    ap.add_argument("--notes", default="")
    ap.add_argument("--out", type=pathlib.Path)
    ap.add_argument("--sign-file", type=pathlib.Path, help="读取并原子更新已有 manifest.json")
    args = ap.parse_args()
    path = key_path()
    try:
        if args.generate:
            if any((args.sign_file, args.out, args.version, args.url, args.sha256, args.notes)):
                ap.error("--generate 不能和签名操作混用")
            print("Generated keypair. Public key hex:", generate_keypair(path))
            return
        if args.sign_file:
            if any((args.out, args.version, args.url, args.sha256, args.notes)):
                ap.error("--sign-file 不能和新建清单参数混用")
            destination = args.sign_file
            values = json.loads(destination.read_text(encoding="utf-8-sig"))
        else:
            if not (args.version and args.url and args.sha256 and args.out):
                ap.error("--version, --url, --sha256, --out are required")
            destination = args.out
            values = dict(version=args.version, url=args.url, sha256=args.sha256, notes=args.notes)
        if destination.resolve() in {path.resolve(), path.with_name("update_ed25519_public.hex").resolve()}:
            ap.error("清单输出路径不能覆盖密钥")
        key = read_key(path, embedded_public_hex())
        write_manifest(destination, signed_manifest(values, key))
        print("Signed manifest written to", destination)
    except (ValueError, OSError) as exc:
        ap.error(str(exc))


if __name__ == "__main__":
    main()
