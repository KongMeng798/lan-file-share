"""Windows end-to-end check of the shipped stdio MCP adapter and native send approval."""

import argparse
from contextlib import ExitStack
import ctypes
from ctypes import wintypes as w
import json
import os
from pathlib import Path
from queue import Queue
import socket
import subprocess
import tempfile
from threading import Thread
import time

ROOT = Path(__file__).resolve().parents[1]


def wait(action, seconds=15):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        result = action()
        if result:
            return result
        time.sleep(0.1)
    raise AssertionError(f"check timed out: {action.__name__}")


def child(stack, executable, env, *args, stdio=True):
    kwargs = dict(stdin=subprocess.PIPE, stdout=subprocess.PIPE, encoding="utf-8") if stdio else {}
    proc = subprocess.Popen([str(executable), *map(str, args)], env=env, **kwargs)
    stack.callback(proc.wait, 10)
    stack.callback(proc.kill)
    return proc


def reader(proc):
    queue = Queue()

    def pump():
        try:
            for line in proc.stdout:
                queue.put(json.loads(line))
        finally:
            queue.put(None)

    Thread(target=pump, daemon=True).start()

    def read():
        message = queue.get(timeout=20)
        assert message is not None, f"stdio closed (exit: {proc.poll()})"
        return message

    return read


def write(proc, message):
    proc.stdin.write(json.dumps(message) + "\n")
    proc.stdin.flush()


class Mcp:
    def __init__(self, proc, version="2025-11-25"):
        self.proc = proc
        self.read = reader(proc)
        self.next_id = 0
        reply = self.request("initialize", {
            "protocolVersion": version, "capabilities": {},
            "clientInfo": {"name": "verify-mcp", "version": "1"},
        })
        assert reply["protocolVersion"] == version, reply
        assert reply["serverInfo"]["name"] == "lan-file-share", reply
        write(proc, {"jsonrpc": "2.0", "method": "notifications/initialized"})

    def start(self, method, params):
        self.next_id += 1
        write(self.proc, {"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params})
        return self.next_id

    def finish(self, request_id):
        reply = self.read()
        assert reply["id"] == request_id, reply
        return reply

    def request(self, method, params):
        return self.finish(self.start(method, params))["result"]

    def tool(self, name, arguments=None):
        return self.request("tools/call", {"name": name, "arguments": arguments or {}})


def error(result, text):
    assert result["isError"] and text in result["content"][0]["text"], result


def confirmation(pid, expected=()):
    user32 = ctypes.WinDLL("user32", use_last_error=True)
    callback_type = ctypes.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
    user32.EnumWindows.argtypes = user32.EnumChildWindows.argtypes = None
    user32.GetWindowThreadProcessId.argtypes = [w.HWND, ctypes.POINTER(w.DWORD)]
    user32.GetWindowTextW.argtypes = [w.HWND, w.LPWSTR, ctypes.c_int]
    user32.GetDlgItem.argtypes = [w.HWND, ctypes.c_int]
    user32.GetDlgItem.restype = w.HWND
    user32.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]

    def title(hwnd):
        buf = ctypes.create_unicode_buffer(8192)
        user32.GetWindowTextW(hwnd, buf, len(buf))
        return buf.value

    def locate():
        dialogs = []

        @callback_type
        def visit(hwnd, _):
            process = w.DWORD()
            user32.GetWindowThreadProcessId(hwnd, ctypes.byref(process))
            if process.value == pid and title(hwnd) == "Lan File Share · AI 发送确认":
                dialogs.append(hwnd)
            return True

        user32.EnumWindows(visit, 0)
        return dialogs[0] if dialogs else None

    hwnd = wait(locate)
    labels = []

    @callback_type
    def visit_child(child_hwnd, _):
        labels.append(title(child_hwnd))
        return True

    user32.EnumChildWindows(w.HWND(hwnd), visit_child, 0)
    text = "\n".join(labels)
    assert all(item in text for item in expected), text

    def click(yes):
        button = user32.GetDlgItem(hwnd, 6 if yes else 7)
        assert button and user32.PostMessageW(button, 0x00F5, 0, 0)
        wait_closed()

    def wait_closed():
        wait(lambda: not locate())

    return click, wait_closed


def port():
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin_dir", type=Path, help="directory containing the Windows app and MCP adapter")
    parser.add_argument("host", type=Path, help="lanfile-protocol-check.exe test host")
    args = parser.parse_args()
    bin_dir = args.bin_dir.resolve()
    adapter = bin_dir / "lan-file-share-mcp.exe"
    app = next(path for path in (bin_dir / "Lan File Share.exe", bin_dir / "lan-file-share.exe") if path.is_file())
    work = ROOT / ".local"
    work.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="verify-mcp-", dir=work) as temp, ExitStack() as stack:
        root = Path(temp)
        local = root / "local"
        state = local / "LanFileShare"
        state.mkdir(parents=True)
        receiver_state = root / "recipient"
        env = dict(os.environ, LOCALAPPDATA=str(local), LANFILE_TESTING="1", LANFILE_HOST="127.0.0.1")
        sender_port, recipient_port = port(), port()
        while sender_port == recipient_port:
            recipient_port = port()
        sender_env = dict(env, LANFILE_PORT=str(sender_port))
        receiver_env = dict(env, LANFILE_PORT=str(recipient_port))
        mcp = Mcp(child(stack, adapter, env))
        error(mcp.tool("list_devices"), "请先打开")
        names = {tool["name"] for tool in mcp.request("tools/list", {})["tools"]}
        assert names == {"list_devices", "send_files", "transfer_status"}, names
        for version in ("2024-11-05", "2025-03-26", "2025-06-18"):
            other = Mcp(child(stack, adapter, env), version)
            assert len(other.request("tools/list", {})["tools"]) == 3

        def host(config, directory):
            proc = child(stack, args.host.resolve(), config, directory)
            read = reader(proc)
            assert read()["ready"]

            def command(command_name, **params):
                write(proc, {"command": command_name, "args": params})
                reply = read()
                assert reply.get("ok") is not False, reply
                return reply

            return proc, command

        _, receive = host(receiver_env, receiver_state)
        recipient = "MCP 测试接收端"
        receive("rename", name=recipient)
        receive("create")
        fixture, prepare = host(sender_env, state)
        prepare("join", code=receive("invite")["qr"])
        peer_id = prepare("snapshot")["peers"][0]["id"]
        fixture.stdin.close()
        assert fixture.wait(timeout=10) == 0
        (state / "engine.json").write_text(json.dumps({
            "peer_hints": [{"id": peer_id, "host": "127.0.0.1", "port": recipient_port}],
        }), encoding="utf-8")
        fixture, prepare = host(sender_env, state)
        prepare("peer_address", peer=peer_id, address="100.64.22.8")
        assert prepare("snapshot")["peers"][0]["private_ip"] == "100.64.22.8"
        fixture.stdin.close()
        assert fixture.wait(timeout=10) == 0
        gui = child(stack, app, sender_env, stdio=False)

        def online():
            result = mcp.tool("list_devices")
            devices = result.get("structuredContent", {}).get("devices", [])
            assert all(set(device) <= {"id", "name", "online", "platform"} for device in devices), devices
            return any(device["id"] == peer_id and device["online"] for device in devices)

        wait(online)
        assert gui.poll() is None
        send = {"name": "send_files"}
        file = root / "资料一.txt"
        other_file = root / "资料二.txt"
        files = {file: b"first fixture", other_file: b"second fixture"}
        for path, contents in files.items():
            path.write_bytes(contents)
        error(mcp.tool("send_files", {"peer_id": "a" * 64, "paths": [str(file)]}), "不在设备组")
        error(mcp.tool("send_files", {"peer_id": peer_id, "paths": ["*.txt"]}), "绝对路径")
        arguments = {"peer_id": peer_id, "paths": list(map(str, files))}
        send["arguments"] = arguments
        request_id = mcp.start("tools/call", send)
        confirmation(gui.pid, (recipient, str(file), str(other_file)))[0](False)
        error(mcp.finish(request_id)["result"], "未确认发送")
        assert not receive("snapshot")["transfers"]

        # A separate client session can cancel without a later approval sending anything.
        request_id = mcp.start("tools/call", send)
        _, wait_closed = confirmation(gui.pid)
        write(mcp.proc, {"jsonrpc": "2.0", "method": "notifications/cancelled",
                         "params": {"requestId": request_id}})
        # Aborting the stdio client also closes the pipe, even when the client
        # discards its cancelled request instead of waiting for a reply.
        mcp.proc.stdin.close()
        assert mcp.proc.wait(timeout=10) == 0
        wait_closed()
        mcp = Mcp(child(stack, adapter, env))
        assert not receive("snapshot")["transfers"]

        request_id = mcp.start("tools/call", send)
        confirmation(gui.pid, (recipient, str(file), str(other_file)))[0](True)
        result = mcp.finish(request_id)["result"]["structuredContent"]
        ids = result["transfer_ids"]
        assert result["state"] == "submitted" and len(set(ids)) == 2, result

        def saved():
            result = mcp.tool("transfer_status", {"transfer_ids": ids})["structuredContent"]
            return result["transfers"] if all(row["state"] == "saved" for row in result["transfers"]) else None

        rows = wait(saved)
        assert [row["name"] for row in rows] == [file.name, other_file.name], rows
        incoming = receive("snapshot")["transfers"]
        assert len(incoming) == 2 and all(row["state"] == "saved" for row in incoming), incoming
        for path, contents in files.items():
            assert (receiver_state / "received" / path.name).read_bytes() == contents
        print("MCP stdio negotiated; native denial/cancellation verified; both files saved intact")


if __name__ == "__main__":
    main()
