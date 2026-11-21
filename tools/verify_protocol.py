"""Independent LAN/1 interoperability check against a local Rust Engine.

Development only: uses Python and cryptography; neither ships in the clients.
By default runs 8 MiB. Use --bytes 2147483648 to exercise 64-bit offsets.
"""

import argparse
import base64
from contextlib import contextmanager
from datetime import datetime, timedelta, timezone
import hashlib
import json
import os
from pathlib import Path
import secrets
import socket
import ssl
import struct
import subprocess
import tempfile
import time

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.x509.oid import NameOID


ROOT = Path(__file__).resolve().parents[1]
BLOCK = bytes(range(256)) * 256
TIMEOUT = 15


def b64(value):
    return base64.urlsafe_b64encode(value).rstrip(b"=").decode("ascii")


def unb64(value):
    return base64.urlsafe_b64decode(value + "=" * (-len(value) % 4))


def spki(key):
    return key.public_bytes(
        serialization.Encoding.DER, serialization.PublicFormat.SubjectPublicKeyInfo
    )


def frame(sock, value):
    data = json.dumps(value, ensure_ascii=False, separators=(",", ":")).encode()
    sock.sendall(struct.pack("!I", len(data)) + data)


def read(sock, n):
    chunks = bytearray()
    while len(chunks) < n:
        data = sock.recv(n - len(chunks))
        if not data:
            raise EOFError(f"expected {n} bytes; got {len(chunks)}")
        chunks.extend(data)
    return bytes(chunks)


def unframe(sock):
    n = struct.unpack("!I", read(sock, 4))[0]
    assert 1 <= n <= 1048576, n
    return json.loads(read(sock, n))


class Peer:
    def __init__(self, root, label):
        self.key = ec.generate_private_key(ec.SECP256R1())
        name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, label)])
        now = datetime.now(timezone.utc)
        cert = (
            x509.CertificateBuilder()
            .subject_name(name)
            .issuer_name(name)
            .public_key(self.key.public_key())
            .serial_number(x509.random_serial_number())
            .not_valid_before(now - timedelta(days=1))
            .not_valid_after(now + timedelta(days=90))
            .sign(self.key, hashes.SHA256())
        )
        self.id = hashlib.sha256(spki(cert.public_key())).hexdigest()
        cert_path, key_path = root / f"{label}.crt", root / f"{label}.key"
        cert_path.write_bytes(cert.public_bytes(serialization.Encoding.PEM))
        key_path.write_bytes(self.key.private_bytes(
            serialization.Encoding.PEM, serialization.PrivateFormat.PKCS8,
            serialization.NoEncryption(),
        ))
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        ctx.minimum_version = ssl.TLSVersion.TLSv1_2
        # TLS still proves private-key possession. Check the invite SPKI pin
        # ourselves before sending any application bytes on this connection.
        ctx.check_hostname = False
        ctx.verify_mode = ssl.CERT_NONE
        ctx.load_cert_chain(cert_path, key_path)
        self.ctx = ctx

    @contextmanager
    def connect(self, invite):
        with socket.create_connection(("127.0.0.1", invite["port"]), TIMEOUT) as tcp:
            with self.ctx.wrap_socket(tcp, server_hostname="lan-file-share.local") as conn:
                leaf = x509.load_der_x509_certificate(conn.getpeercert(binary_form=True))
                assert hashlib.sha256(spki(leaf.public_key())).hexdigest() == invite["id"]
                yield conn

    def request(self, invite, payload):
        with self.connect(invite) as conn:
            frame(conn, payload)
            return unframe(conn)


def must_deny(peer, invite, packet):
    try:
        response = peer.request(invite, packet)
    except (ssl.SSLError, ConnectionResetError, EOFError):
        return
    assert response.get("ok") is False, "authorization must fail closed"
    assert not response.get("files"), "protected listing exposed"


def check_ledger(events, required_keys):
    pending = {}
    for event in events:
        raw = unb64(event["p"])
        payload = json.loads(raw)
        key = serialization.load_der_public_key(unb64(payload["by"]))
        key.verify(unb64(event["s"]), raw, ec.ECDSA(hashes.SHA256()))
        event_id = hashlib.sha256(raw).hexdigest()
        assert event_id not in pending, "duplicate event"
        pending[event_id] = payload

    processed = set()
    members = set()
    while pending:
        ready = [event_id for event_id, payload in pending.items()
                 if set(payload["parents"]).issubset(processed)]
        assert ready, "unresolved group history"
        for event_id in ready:
            payload = pending.pop(event_id)
            if payload["op"] in ("root", "add"):
                members.add(hashlib.sha256(unb64(payload["who"])).hexdigest())
            elif payload["op"] == "remove":
                members.discard(payload["who"])
            processed.add(event_id)
    assert members == set(required_keys), (members, required_keys)


def delegated_add(events, inviter, member):
    raw = json.dumps({
        "op": "add",
        "by": b64(spki(inviter.key.public_key())),
        "who": b64(spki(member.key.public_key())),
        "parents": sorted(hashlib.sha256(unb64(e["p"])).hexdigest() for e in events),
        "nonce": b64(secrets.token_bytes(16)),
    }).encode()
    return {"p": b64(raw), "s": b64(inviter.key.sign(raw, ec.ECDSA(hashes.SHA256())))}


def blocks(start, length):
    while length:
        index = start % len(BLOCK)
        size = min(length, len(BLOCK) - index)
        yield BLOCK[index:index + size]
        length -= size
        start += size


def digest_blocks(size):
    digest = hashlib.sha256()
    for data in blocks(0, size):
        digest.update(data)
    return digest.hexdigest()


def run(proc, root, size):
    assert json.loads(proc.stdout.readline())["ready"] is True

    def command(name, **args):
        proc.stdin.write(json.dumps({"command": name, "args": args}) + "\n")
        proc.stdin.flush()
        response = json.loads(proc.stdout.readline())
        assert response.get("ok") is not False, (name, response)
        return response

    target = root / "receive"
    target.mkdir()
    command("directory", path=str(target))
    command("create")
    invite_code = command("invite")["code"]
    prefix, payload = invite_code.split(".", 1)
    assert prefix == "LFS1"
    invite = json.loads(unb64(payload))
    assert len(invite["token"]) >= 22
    first = Peer(root, "first")
    outsider = Peer(root, "outsider")
    must_deny(outsider, invite, {"op": "sync", "events": [], "name": "outsider", "files": []})
    pair = first.request(invite, {"op": "pair", "token": invite["token"], "name": "测试手机"})
    assert pair.get("ok") is True
    check_ledger(pair["events"], [invite["id"], first.id])
    must_deny(outsider, invite, {"op": "pair", "token": invite["token"], "name": "outsider"})
    print("Authenticated pairing, signed membership and single-use invitation: OK", flush=True)

    delegated = Peer(root, "delegated")
    events = pair["events"] + [delegated_add(pair["events"], first, delegated)]
    sync_packet = {"op": "sync", "events": events, "name": "新设备", "files": []}
    must_deny(outsider, invite, sync_packet)
    accepted = delegated.request(invite, sync_packet)
    assert accepted.get("ok") is True, accepted
    check_ledger(accepted["events"], [invite["id"], first.id, delegated.id])
    print("New member verified from delegated signed history: OK", flush=True)

    push = {"op": "push", "file": {"id": secrets.token_hex(16), "name": "测试文件.bin",
                                  "size": size, "sha256": digest_blocks(size)}}
    with first.connect(invite) as conn:
        frame(conn, push)
        reply = unframe(conn)
        assert reply["ok"] is True and reply["offset"] == 0, reply
        sent = max(65536, size // 4)
        for data in blocks(0, sent):
            conn.sendall(data)
    assert not (target / push["file"]["name"]).exists(), "published partial data"
    with first.connect(invite) as conn:
        frame(conn, push)
        reply = unframe(conn)
        assert reply["ok"] is True and 0 < reply["offset"] <= sent, reply
        offset = reply["offset"]
        for data in blocks(offset, size - offset):
            conn.sendall(data)
        assert unframe(conn)["ok"] is True
    final = target / push["file"]["name"]
    with final.open("rb") as stream:
        assert hashlib.file_digest(stream, "sha256").hexdigest() == push["file"]["sha256"]
    replay = first.request(invite, push)
    assert replay["ok"] is True and replay["complete"] is True, replay
    assert len(list(target.glob("*.bin"))) == 1
    print(f"Push interruption, resume at {offset} bytes, verified final and idempotent receipt: OK", flush=True)

    command("share", paths=[str(final)])
    deadline = time.monotonic() + max(TIMEOUT, size / (20 * 1024 * 1024))
    while True:
        sync = first.request(invite, {"op": "sync", "events": pair["events"], "name": "测试手机", "files": []})
        assert sync["ok"] is True
        shares = [f for f in sync["files"] if f["name"] == final.name]
        if shares or time.monotonic() >= deadline:
            break
        time.sleep(.1)
    assert len(shares) == 1, sync
    share = shares[0]
    offset = size // 2
    with first.connect(invite) as conn:
        frame(conn, {"op": "get", "id": share["id"], "sha256": share["sha256"], "offset": offset})
        response = unframe(conn)
        assert response["ok"] is True and response["file"] == share
        for expected in blocks(offset, size - offset):
            assert read(conn, len(expected)) == expected
    get_old = {"op": "get", "id": share["id"], "sha256": share["sha256"], "offset": offset}
    with final.open("r+b") as stream:
        stream.write(b"\xff")
    must_deny(first, invite, get_old)
    command("unshare", id=share["id"])
    must_deny(first, invite, get_old)

    late = Peer(root, "late")
    late_events = accepted["events"] + [delegated_add(accepted["events"], first, late)]
    command("remove", peer=first.id)
    revoked_sync = {"op": "sync", "events": late_events, "name": "旧设备", "files": []}
    must_deny(first, invite, revoked_sync)
    must_deny(late, invite, revoked_sync)
    still_authorized = delegated.request(invite, {**revoked_sync, "name": "新设备"})
    assert still_authorized["ok"] is True
    assert {p["id"] for p in command("snapshot")["peers"]} == {delegated.id}
    print("Shared offset download, source version check, unpublish and revocation: OK", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path, help="compiled lanfile-protocol-check.exe")
    parser.add_argument("--bytes", type=int, default=8 * 1024 * 1024)
    args = parser.parse_args()
    if args.bytes < 262144:
        parser.error("use at least 262144 bytes")
    with tempfile.TemporaryDirectory(prefix="protocol-check-", dir=ROOT / ".local") as workspace:
        root = Path(workspace)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        env = dict(os.environ, LANFILE_PORT=str(port), LANFILE_TESTING="1")
        proc = subprocess.Popen([args.exe.resolve(), root / "data"], stdin=subprocess.PIPE,
                                stdout=subprocess.PIPE, text=True, encoding="utf-8", env=env)
        try:
            run(proc, root, args.bytes)
        finally:
            proc.stdin.close()
            try:
                proc.wait(3)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
            proc.stdout.close()


if __name__ == "__main__":
    main()
