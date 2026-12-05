"""Check cross-platform packaging and Android entry points before merging."""

import argparse
from pathlib import Path
import re
import tomllib
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
ANDROID = "{http://schemas.android.com/apk/res/android}"
WIX = "{http://schemas.microsoft.com/wix/2006/wi}"


def one_match(pattern, text):
    matches = re.findall(pattern, text, re.M)
    if len(matches) != 1:
        raise ValueError(f"expected one value matching {pattern!r}, got {matches!r}")
    return matches[0]


def check_versions(read, tag=None):
    cargo = tomllib.loads(read("windows/Cargo.toml"))["package"]["version"]
    versions = {"Windows Cargo.toml": cargo}
    for path in ("windows/Cargo.lock", "tools/protocol-check/Cargo.lock"):
        entries = tomllib.loads(read(path))["package"]
        (package,) = (entry for entry in entries if entry["name"] == "lan-file-share")
        versions[path] = package["version"]
    gradle = read("android/app/build.gradle.kts")
    versions["Android versionName"] = one_match(r'^\s*versionName\s*=\s*"(\d+\.\d+\.\d+)"\s*$', gradle)
    product = ET.fromstring(read("windows/installer/LanFileShare.wxs")).find(f"{WIX}Product")
    versions["Windows MSI ProductVersion"] = product.attrib["Version"]
    if tag:
        versions["release tag"] = tag.removeprefix("v") if tag.startswith("v") else ""
    if not re.fullmatch(r"\d+\.\d+\.\d+", cargo) or set(versions.values()) != {cargo}:
        raise ValueError(f"align the release versions: {versions!r}")
    if product.get("UpgradeCode") != "7936F214-387D-5233-9F6E-6DAFEAC9539E":
        raise ValueError("preserve the Windows MSI UpgradeCode for in-place updates")


def check_android_entries(read):
    app = ET.fromstring(read("android/app/src/main/AndroidManifest.xml")).find("application")
    if app.get(ANDROID + "usesCleartextTraffic") != "false":
        raise ValueError("keep the Android application cleartext opt-out")
    allowed = {("activity", ".ui.MainActivity")}
    exported = set()
    for node in app:
        if node.tag not in {"activity", "activity-alias", "service", "receiver", "provider"}:
            continue
        key = node.tag, node.attrib[ANDROID + "name"]
        flag = node.get(ANDROID + "exported")
        if flag not in {"true", "false"}:
            raise ValueError(f"declare android:exported explicitly for {key!r}")
        if flag == "true":
            exported.add(key)
    if exported != allowed:
        raise ValueError(f"unexpected Android cross-app entry points: {exported - allowed!r}; removed: {allowed - exported!r}")


def check(root, tag=None):
    def read(path):
        return (root / path).read_text(encoding="utf-8")

    check_versions(read, tag)
    check_android_entries(read)


def check_interop_results(results):
    report = results / "TEST-local.lanfileshare.core.WindowsInteropTest.xml"
    suite = ET.parse(report).getroot()
    cases = suite.findall("testcase")
    if (not cases or int(suite.attrib["tests"]) != len(cases)
            or any(int(suite.attrib[field]) != 0 for field in ("skipped", "failures", "errors"))
            or any(case.find(tag) is not None for case in cases for tag in ("skipped", "failure", "error"))):
        raise ValueError(f"every WindowsInteropTest case must run and pass; see {report}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tag", nargs="?", help="compare an optional release tag with the package versions")
    parser.add_argument("--interop-results", type=Path, help="directory of Android JUnit XML reports")
    args = parser.parse_args()
    try:
        check(ROOT, args.tag)
        if args.interop_results is not None:
            check_interop_results(args.interop_results)
    except (OSError, ValueError, KeyError, AttributeError, ET.ParseError) as error:
        parser.exit(1, f"Project check failed: {error}\n")
    print("Project checks passed")
