"""Pure installer checks; no cargo, network, Docker or shared resource is reached."""
import copy
import datetime as dt
import hashlib
import importlib.util
import io
import json
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('audit_tool', Path(__file__).resolve().parents[2] / 'audit-tool.py')
tool = importlib.util.module_from_spec(spec)
spec.loader.exec_module(tool)


class AuditToolTest(unittest.TestCase):
    def test_installer_identifies_both_https_requests_and_checks_the_actual_locked_repair(self):
        lock = 'version = 4\n[[package]]\nname = "pin-project-lite"\nversion = "0.2.17"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "' + 'a' * 64 + '"\n'
        stream = io.BytesIO()
        with tarfile.open(fileobj=stream, mode='w:gz') as archive:
            for name, text in [('Cargo.toml', '[package]\nname="cargo-audit"\nversion="1.0.0"\n'), ('Cargo.lock', lock)]:
                member = tarfile.TarInfo('cargo-audit-1.0.0/' + name)
                member.size = len(text.encode())
                archive.addfile(member, io.BytesIO(text.encode()))
        data = stream.getvalue()
        metadata = {'crate': {'max_stable_version': '1.0.0'}, 'versions': [{'num': '1.0.0', 'yanked': False, 'checksum': hashlib.sha256(data).hexdigest()}]}
        urls, commands = [], []

        def open_request(request, **options):
            self.assertEqual(options, {'timeout': 60})
            self.assertEqual(request.get_header('User-agent'), tool.USER_AGENT)
            self.assertEqual(request.get_method(), 'GET')
            urls.append(request.full_url)
            return io.BytesIO(json.dumps(metadata).encode() if len(urls) == 1 else data)

        def cargo(command, *, cwd, check):
            self.assertTrue(check)
            self.assertTrue(Path(cwd).is_dir())
            commands.append(command)
            if command[1] == 'update':
                self.assertEqual(command, ['cargo', 'update', '--manifest-path', str(Path(cwd) / 'Cargo.toml'), '-p', 'pin-project-lite'])
                (Path(cwd) / 'Cargo.lock').write_text(lock.replace('0.2.17', '0.2.19').replace('a' * 64, 'b' * 64))
            else:
                self.assertEqual(command, ['cargo', 'install', '--locked', '--path', str(cwd), '--root', str(destination)])

        with tempfile.TemporaryDirectory() as directory:
            destination = Path(directory) / 'tools'
            now = dt.datetime(2026, 12, 4, tzinfo=dt.timezone.utc)
            with patch.object(tool.urllib.request, 'urlopen', side_effect=open_request), patch.object(tool.subprocess, 'run', side_effect=cargo), patch.object(tool.dt, 'datetime') as clock:
                clock.now.return_value = now
                tool.install(destination)
        self.assertEqual(urls, ['https://crates.io/api/v1/crates/cargo-audit', 'https://static.crates.io/crates/cargo-audit/cargo-audit-1.0.0.crate'])
        self.assertEqual([command[1] for command in commands], ['update', 'install'])

    def test_only_the_compatible_fixed_package_and_its_checksum_can_change(self):
        old = {'version': 4, 'package': [{'name': 'cargo-audit', 'version': '1.0.0'},
               {'name': 'pin-project-lite', 'version': '0.2.17', 'source': 'registry+https://github.com/rust-lang/crates.io-index', 'checksum': 'a' * 64}]}
        fixed = copy.deepcopy(old)
        fixed['package'][1].update(version='0.2.19', checksum='b' * 64)
        tool.checked_lock_delta(old, fixed)
        tool.checked_lock_delta(fixed, fixed)
        absent = {'version': 4, 'package': [old['package'][0]]}
        tool.checked_lock_delta(absent, absent)
        for before, after in [(absent, old), (old, absent), (absent, {**absent, 'version': 3})]:
            with self.assertRaises(ValueError):
                tool.checked_lock_delta(before, after)
        duplicate = copy.deepcopy(fixed)
        duplicate['package'].append(copy.deepcopy(duplicate['package'][1]))
        with self.assertRaises(ValueError):
            tool.checked_lock_delta(duplicate, duplicate)
        for changed in [old, {**fixed, 'version': 3}]:
            with self.assertRaises(ValueError):
                tool.checked_lock_delta(old, changed)
        for field, value in [('name', 'foreign'), ('source', 'git+https://example.test/source'), ('checksum', ''), ('dependencies', ['new-crate'])]:
            changed = copy.deepcopy(fixed)
            changed['package'][1][field] = value
            with self.assertRaises(ValueError):
                tool.checked_lock_delta(old, changed)
        changed = copy.deepcopy(fixed)
        changed['package'][0]['version'] = '2.0.0'
        with self.assertRaises(ValueError):
            tool.checked_lock_delta(old, changed)

    def test_archive_content_is_checked_before_extraction_and_paths_stay_inside(self):
        def archive(name, kind=tarfile.REGTYPE):
            stream = io.BytesIO()
            with tarfile.open(fileobj=stream, mode='w:gz') as tar:
                item = tarfile.TarInfo(name)
                item.type = kind
                if kind == tarfile.REGTYPE:
                    item.size = 4
                    tar.addfile(item, io.BytesIO(b'test'))
                else:
                    item.linkname = 'outside'
                    tar.addfile(item)
            return stream.getvalue()
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            data = archive('cargo-audit-1.0.0/Cargo.toml')
            source = tool.extract(data, hashlib.sha256(data).hexdigest(), root, '1.0.0')
            self.assertEqual((source / 'Cargo.toml').read_bytes(), b'test')
            with self.assertRaises(ValueError):
                tool.extract(data, '0' * 64, root, '1.0.0')
            for name, kind in [('../outside', tarfile.REGTYPE), ('/outside', tarfile.REGTYPE), ('foreign/file', tarfile.REGTYPE), ('cargo-audit-1.0.0/link', tarfile.SYMTYPE), ('cargo-audit-1.0.0/link', tarfile.LNKTYPE)]:
                data = archive(name, kind)
                with self.assertRaises(ValueError):
                    tool.extract(data, hashlib.sha256(data).hexdigest(), root, '1.0.0')


if __name__ == '__main__':
    unittest.main()
