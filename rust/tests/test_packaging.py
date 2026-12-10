"""Offline package publication and ESP support-image layout checks."""
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tarfile
import unittest
from contextlib import redirect_stdout
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import build_firmware as build
import package_host as host
import build_appimage
from dependency_notices import newlib_notice


class HostPackaging(unittest.TestCase):
    def test_archive_preserves_payload_and_previous_release_on_failure(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            binary = root / "rust/target" / host.TARGET / "release/cordial"
            binary.parent.mkdir(parents=True)
            shutil.copy2(shutil.which("true"), binary)
            for name in ("docs/protocol/README.md", "proto/serial/current", "LICENSE",
                         "configs/50-cordial.rules", "packaging/dev.petris.cordial.desktop",
                         "packaging/icons/app-512.png", "packaging/icons/app.svg"):
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(name)
            schema = root / "packaging/dev.petris.cordial.gschema.xml"
            shutil.copy2(host.ROOT / "packaging/dev.petris.cordial.gschema.xml", schema)

            def notices(cargo, platform, features, target, env, output):
                self.assertEqual((cargo, platform, features, target),
                                 (["cargo"], "host", ["desktop"], host.TARGET))
                (output / "notices").mkdir()
                (output / "notices/LICENSE").write_text("dependency license")
                (output / "DEPENDENCIES.md").write_text("dependencies")
                (output / "dependencies.json").write_text("{}")

            with patch.object(host, "ROOT", root), \
                    patch.object(host.subprocess, "check_output", return_value="1.2.3\n"), \
                    patch.object(host.dependency_notices, "record", side_effect=notices), \
                    patch.dict(os.environ, SOURCE_DATE_EPOCH="123"):
                host.package(host.TARGET)
                archive = root / "build/release/cordial-1.2.3-linux-amd64.tar.gz"
                original = archive.read_bytes()
                with tarfile.open(archive) as tar:
                    members = {m.name: m for m in tar}
                    prefix = "cordial-1.2.3-linux-amd64/"
                    self.assertEqual(tar.extractfile(prefix + "cordial").read(), binary.read_bytes())
                    self.assertEqual(tar.extractfile(prefix + "VERSION").read(), b"1.2.3\n")
                    for name in ("docs/protocol/README.md", "dev.petris.cordial.desktop",
                                 "dev.petris.cordial.png", "dev.petris.cordial.svg", "notices/LICENSE",
                                 "share/glib-2.0/schemas/dev.petris.cordial.gschema.xml",
                                 "share/glib-2.0/schemas/gschemas.compiled"):
                        self.assertIn(prefix + name, members)
                    self.assertEqual(tar.extractfile(
                        prefix + "share/glib-2.0/schemas/gschemas.compiled").read(8), b"GVariant")
                    for name, member in members.items():
                        self.assertEqual((member.uid, member.gid, member.mtime), (0, 0, 123))
                        self.assertEqual(member.mode, 0o755 if member.isdir() or name == prefix + "cordial"
                                         else 0o644)
                    checksums = tar.extractfile(prefix + "SHA256SUMS").read().decode().splitlines()
                    for line in checksums:
                        digest, name = line.split("  ./")
                        self.assertEqual(digest, hashlib.sha256(tar.extractfile(prefix + name).read()).hexdigest())
                host.package(host.TARGET)
                self.assertEqual(archive.read_bytes(), original)
                with patch.object(host.dependency_notices, "record", side_effect=ValueError("missing notice")):
                    with self.assertRaisesRegex(ValueError, "missing notice"):
                        host.package(host.TARGET)
                self.assertEqual(archive.read_bytes(), original)
                binary.write_bytes(binary.read_bytes()[:20])
                with self.assertRaisesRegex(ValueError, "Linux x86-64"):
                    host.package(host.TARGET)
                self.assertEqual(archive.read_bytes(), original)

    def test_appimage_launcher_selects_desktop_and_preserves_commands(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            binary = root / "usr/bin/cordial"
            binary.parent.mkdir(parents=True)
            binary.write_text('#!/bin/sh\nprintf \'%s\\n\' "$@"\n')
            binary.chmod(0o755)
            launcher = root / "AppRun"
            launcher.write_text(build_appimage.APP_RUN)
            launcher.chmod(0o755)
            for arguments, expected in (([], ["desktop"]), (["--hidden"], ["desktop", "--hidden"]),
                                        (["tui"], ["tui"]), (["desktop", "--hidden"], ["desktop", "--hidden"]),
                                        (["--version"], ["--version"])):
                with self.subTest(arguments=arguments):
                    result = subprocess.check_output([str(launcher), *arguments], text=True,
                                                     env=dict(os.environ, APPDIR=str(root)))
                    self.assertEqual(result.splitlines(), expected)

    def test_appimage_gtk_hook_preserves_theme_and_backend_without_probes(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            commands = root / "bin"
            commands.mkdir()
            for name in ("dbus-send", "gsettings"):
                command = commands / name
                command.write_text('#!/bin/sh\nprintf probe >> "$PROBE_LOG"\n')
                command.chmod(0o755)
            hook = root / "gtk.sh"
            hook.write_text(build_appimage.GTK_HOOK)
            result = subprocess.check_output([
                "bash", "-eu", "-c", '. "$APPDIR/gtk.sh"; printf "%s\\n" '
                '"$GTK_THEME" "$GDK_BACKEND" "$GTK_PATH" "$GSETTINGS_SCHEMA_DIR" '
                '"$GDK_PIXBUF_MODULE_FILE" "$XDG_DATA_DIRS" "$GIO_MODULE_DIR" '
                '"${GIO_EXTRA_MODULES-unset}" "$GSETTINGS_BACKEND"'], text=True,
                env=dict(os.environ, APPDIR=str(root), GTK_THEME="Custom", GDK_BACKEND="wayland",
                         XDG_DATA_DIRS="/custom/share", PROBE_LOG=str(root / "probes"),
                         GIO_MODULE_DIR="/host/modules", GIO_EXTRA_MODULES="/extra/modules",
                         GSETTINGS_BACKEND="dconf",
                         PATH=str(commands) + os.pathsep + os.environ["PATH"]))
            self.assertEqual(result.splitlines(), [
                "Custom", "wayland", str(root / "usr/lib/gtk-4.0"),
                str(root / "usr/share/glib-2.0/schemas"),
                str(root / "usr/lib/gdk-pixbuf-2.0/2.10.0/loaders.cache"),
                f"{root}/usr/share:/usr/share:/custom/share",
                str(root / "usr/lib/gio/modules"), "unset", "dconf"])
            self.assertFalse((root / "probes").exists())

    def test_appimage_bundles_mime_database_and_source_definitions_with_icons(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            share = root / "share"
            files = {
                "icons/Adwaita/symbolic/actions/list-add-symbolic.svg": b"<svg/>",
                "icons/hicolor/index.theme": b"[Icon Theme]\nName=Hicolor\n",
                "mime/packages/freedesktop.org.xml": b'<mime-info><mime-type type="image/svg+xml"/></mime-info>',
                "mime/mime.cache": b"compiled MIME database",
            }
            for name, data in files.items():
                path = share / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(data)
            appdir = root / "AppDir"
            build_appimage.gtk_data(appdir, share)
            for name, data in files.items():
                self.assertEqual((appdir / "usr/share" / name).read_bytes(), data)

    def test_appimage_pins_tools_and_patches_private_gtk_plugin(self):
        script = '''#!/bin/bash
set -e
copy_lib_tree() { cp -a "$1" "$2"; }
gtk4_libdir="$MODULES"
APPDIR="$DESTINATION"
        copy_lib_tree "$gtk4_libdir" "$APPDIR/"
printf finished
'''
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            cache = root / "cache"
            private = root / "private"
            plugin = private / "linuxdeploy-plugin-gtk.sh"
            approved = {name: script.encode() if name == plugin.name else name.encode()
                        for name in build_appimage.TOOLS}
            pins = {name: (name, hashlib.sha256(data).hexdigest()) for name, data in approved.items()}
            cache.mkdir()
            for name, data in approved.items():
                (cache / name).write_bytes(b"different version" if name == plugin.name else data)
            with patch.dict(build_appimage.TOOLS, pins, clear=True), \
                    patch.object(build_appimage, "urlopen", return_value=io.BytesIO(approved[plugin.name])) as download:
                build_appimage.prepare_tools(cache, private)
            download.assert_called_once_with(pins[plugin.name][0], timeout=120)
            self.assertEqual({path.name: path.read_bytes() for path in private.iterdir()}, approved)
            env = build_appimage.appimage_environment(private, 123)
            self.assertEqual(env["PATH"], str(private) + os.pathsep + os.defpath)
            self.assertEqual(env["TMPDIR"], str(private.parent))
            build_appimage.prepare_gtk_plugin(plugin)
            modules = root / "gtk-4.0"
            destination = root / "AppDir"
            destination.mkdir()
            env.update(MODULES=str(modules), DESTINATION=str(destination))
            self.assertEqual(subprocess.check_output([str(plugin)], env=env), b"finished")
            self.assertEqual(list(destination.iterdir()), [])
            modules.mkdir()
            (modules / "module.so").write_bytes(b"module")
            self.assertEqual(subprocess.check_output([str(plugin)], env=env), b"finished")
            self.assertEqual((destination / "gtk-4.0/module.so").read_bytes(), b"module")
            self.assertEqual((cache / plugin.name).read_bytes(), approved[plugin.name])

            upstream = root / "upstream-gtk.sh"
            upstream.write_text(script.replace("$gtk4_libdir", "$other_libdir"))
            with self.assertRaisesRegex(ValueError, "Pinned GTK plugin module copy"):
                build_appimage.prepare_gtk_plugin(upstream)

    def test_appimage_runtime_preserves_notices_and_rejects_mismatched_text(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            source = root / "notices/appimage-runtime"
            shutil.copytree(build_appimage.ROOT / "notices/appimage-runtime", source)
            documentation = root / "docs"
            inventory = {"native": []}
            with patch.object(build_appimage, "ROOT", root):
                build_appimage.runtime_notices(documentation, inventory)
                self.assertEqual({entry["name"] for entry in inventory["native"]}, {
                    "AppImage type 2 runtime", "musl libc", "libfuse", "squashfuse",
                    "Zstandard", "zlib", "mimalloc"})
                for entry in inventory["native"]:
                    for notice in entry["notices"]:
                        copied = documentation / notice["file"]
                        self.assertEqual(copied.read_bytes(), (source / copied.name).read_bytes())
                        self.assertEqual(hashlib.sha256(copied.read_bytes()).hexdigest(), notice["sha256"])
                (source / "musl-COPYRIGHT").write_text("wrong notice")
                with self.assertRaisesRegex(ValueError, "notice checksum mismatch: musl-COPYRIGHT"):
                    build_appimage.runtime_notices(root / "bad-docs", {"native": []})
                with patch.dict(build_appimage.TOOLS, {"runtime-x86_64": ("runtime", "wrong digest")}):
                    with self.assertRaisesRegex(ValueError, "do not match the pinned runtime"):
                        build_appimage.runtime_notices(root / "wrong-runtime", {"native": []})


class EspBuild(unittest.TestCase):
    def cargo(self, messages, returncode=0):
        script = ('import sys; assert sys.argv[-1] == "--message-format=json-render-diagnostics"; '
                  'sys.stdout.write(sys.argv[1]); '
                  'sys.stderr.write("Cargo diagnostic\\n" if int(sys.argv[2]) else ""); '
                  'sys.exit(int(sys.argv[2]))')
        return [sys.executable, "-c", script, messages, str(returncode)]

    def test_current_sdk_is_packaged_with_multiple_cached_outputs(self):
        for fresh in (False, True):
            with self.subTest(fresh=fresh), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                current = root / "build/esp-idf-sys-current/out/build"
                stale = root / "build/esp-idf-sys-stale/out/build"
                messages = [
                    {"reason": "build-script-executed", "package_id": "registry+test#other@1.0.0",
                     "out_dir": str(stale.parent)},
                    {"reason": "build-script-executed", "package_id": "registry+test#esp-idf-sys@0.38.1",
                     "out_dir": str(current.parent)},
                    {"reason": "compiler-artifact", "package_id": "registry+test#esp-idf-sys@0.38.1",
                     "fresh": fresh},
                    {"reason": "build-finished", "success": True},
                ]
                sdk = build.esp_build(self.cargo("".join(json.dumps(m) + "\n" for m in messages)), os.environ)
                self.assertEqual(sdk, current)
                output = root / "package"
                output.mkdir()
                elf = root / "firmware.elf"
                elf.write_bytes(b"elf")
                board = root / "board.json"
                def package_images(argv, env):
                    self.assertEqual(argv, [root / "bin/python", build.ROOT / "tools/esp_images.py",
                                            str(board), "production", current, elf, output / "cordial-board.bin"])
                    argv[-1].write_bytes(b"application")
                with patch.object(build.subprocess, "check_output", return_value=""), \
                        patch.object(build, "esp_startup_frames", return_value={}), \
                        patch.object(build, "command", side_effect=package_images) as run, \
                        patch.object(build.artifact, "inspect", return_value={}), \
                        patch.object(build.artifact, "manifest", return_value={}):
                    build.package({"chip": "esp32s3", "profile": "production"}, sdk, elf, output, "board",
                                  Path("gcc"), {"IDF_PYTHON_ENV_PATH": str(root), "CORDIAL_CONFIG": str(board)})
                run.assert_called_once()

    def test_invalid_or_missing_sdk_messages_fail_clearly(self):
        message = {"reason": "build-script-executed", "package_id": "registry+test#esp-idf-sys@0.38.1"}
        invalid = [None, "", "relative/out", 5, []]
        cases = [("", "Expected one esp-idf-sys"), ("{invalid\n", "Invalid Cargo JSON")]
        cases += [(json.dumps(message | {"out_dir": value}) + "\n", "invalid esp-idf-sys OUT_DIR")
                  for value in invalid]
        cases.append((json.dumps(message) + "\n", "invalid esp-idf-sys OUT_DIR"))
        valid = json.dumps(message | {"out_dir": str(build.ROOT / "target/out")}) + "\n"
        cases.append((valid * 2, "Expected one esp-idf-sys"))
        for messages, error in cases:
            with self.subTest(messages=messages), self.assertRaisesRegex(ValueError, error):
                build.esp_build(self.cargo(messages), os.environ)

    def test_diagnostics_and_failed_exit_survive_output_discovery(self):
        popen = subprocess.Popen
        with tempfile.TemporaryFile(mode="w+") as diagnostics, redirect_stdout(io.StringIO()) as output, \
                patch.object(build.subprocess, "Popen", side_effect=lambda *args, **kwargs:
                             popen(*args, stderr=diagnostics, **kwargs)) as spawn:
            with self.assertRaises(subprocess.CalledProcessError) as failure:
                build.esp_build(self.cargo("native tool output\n{invalid\n", 101), os.environ)
            self.assertEqual(failure.exception.returncode, 101)
            self.assertNotIn("stderr", spawn.call_args.kwargs)
            self.assertEqual(output.getvalue(), "native tool output\n")
            diagnostics.seek(0)
            self.assertEqual(diagnostics.read(), "Cargo diagnostic\n")

    def test_only_esp_builds_discover_sdk_and_pass_it_to_packaging(self):
        for board in ("pico2_w", "esp32s3"):
            for clippy in (False, True):
                with self.subTest(board=board, clippy=clippy), tempfile.TemporaryDirectory() as temp, \
                        patch.object(build, "ROOT", Path(temp, "rust")), \
                        patch.object(build.firmware_dependencies, "prepare_btstack"), \
                        patch.object(build, "tool", side_effect=Path), \
                        patch.object(build, "command") as command, \
                        patch.object(build, "esp_build", return_value=Path(temp, "sdk/build")) as esp, \
                        patch.object(build, "package") as package, \
                        patch.object(build, "release_docs"), \
                        patch.object(build.dependency_notices, "record"), \
                        patch.dict(os.environ, CORDIAL_VERSION="1.2.3", IDF_PATH=temp,
                                   IDF_PYTHON_ENV_PATH=temp, LIBCLANG_PATH=temp):
                    build.build(build.firmware_config.ROOT / "boards" / f"{board}.json",
                                "production", temp, clippy=clippy)
                    discover = board == "esp32s3" and not clippy
                    self.assertEqual(esp.called, discover)
                    self.assertEqual(command.called, not discover)
                    if clippy:
                        package.assert_not_called()
                    else:
                        self.assertEqual(package.call_args.args[1], esp.return_value if discover else None)
                        backend = "esp-nimble-esp-idf" if discover else "btstack-pico-sdk-cyw43"
                        self.assertEqual(package.call_args.args[4], f"{board}-{backend}")


class Packaging(unittest.TestCase):
    def test_newlib_notice_layouts(self):
        for relative in ('share/licenses/arm-none-eabi-newlib/COPYING.NEWLIB',
                         'share/doc/libnewlib-arm-none-eabi/copyright', 'license.txt'):
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                notice = root / relative
                notice.parent.mkdir(parents=True, exist_ok=True)
                notice.write_text('newlib license')
                self.assertEqual(newlib_notice(root / 'bin/arm-none-eabi-gcc'), notice)

    def test_failed_package_keeps_previous_and_success_replaces_whole_package(self):
        with tempfile.TemporaryDirectory() as temp:
            output = Path(temp, "board")
            output.mkdir()
            (output / "old.bin").write_bytes(b"old")
            def populate(staged):
                (staged / "new.bin").write_bytes(b"new")
                raise ValueError("manifest mismatch")
            with self.assertRaisesRegex(ValueError, "manifest mismatch"):
                build.publish(output, populate)
            self.assertEqual(list(output.iterdir()), [output / "old.bin"])
            self.assertEqual((output / "old.bin").read_bytes(), b"old")
            build.publish(output, lambda staged: (staged / "new.bin").write_bytes(b"new"))
            self.assertEqual({p.name for p in output.iterdir()}, {"new.bin", "SHA256SUMS"})
            self.assertEqual((output / "SHA256SUMS").read_text(),
                             hashlib.sha256(b"new").hexdigest() + "  new.bin\n")

if __name__ == "__main__":
    unittest.main()
