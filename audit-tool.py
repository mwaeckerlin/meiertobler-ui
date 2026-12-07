"""Install the published cargo-audit source after a narrowly checked tool-lock repair."""
import argparse
import datetime as dt
import hashlib
import io
import json
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
import tomllib
import urllib.request

PACKAGE = 'pin-project-lite'
# SECURITY-WORKAROUND: upstream issue 100, reviewed 2026-12-04; affected
# pin-project-lite releases violate the Drop guarantee. 0.2.19 is the first fix.
# Apply no repair once the published audit tool contains this fix itself.
FIXED = (0, 2, 19)
REVIEW = dt.date(2027, 1, 3)
SOURCE = 'https://github.com/taiki-e/pin-project-lite/issues/100'
USER_AGENT = 'meiertobler-ui-audit-tool (https://github.com/mwaeckerlin/meiertobler-ui)'


def download(url):
    request = urllib.request.Request(url, headers={'User-Agent': USER_AGENT})
    with urllib.request.urlopen(request, timeout=60) as response:
        return response.read()


def version(value):
    if not re.fullmatch(r'[0-9]+\.[0-9]+\.[0-9]+', value):
        raise ValueError('a stable three-part version is required')
    return tuple(map(int, value.split('.')))


def lock_package(lock):
    found = [p for p in lock['package'] if p['name'] == PACKAGE]
    if len(found) > 1:
        raise ValueError('the audit-tool lock contains ambiguous affected packages')
    return found[0] if found else None


def checked_lock_delta(before, after):
    old, new = lock_package(before), lock_package(after)
    if old is None or new is None:
        if old != new or before != after:
            raise ValueError('a lock without the affected package must remain unchanged')
        return
    if version(new['version']) < FIXED or new['source'] != 'registry+https://github.com/rust-lang/crates.io-index':
        raise ValueError('the resolved audit-tool package does not contain the upstream fix')
    if not re.fullmatch(r'[a-f0-9]{64}', new.get('checksum', '')):
        raise ValueError('the updated package has no registry checksum')
    if {k: v for k, v in old.items() if k not in {'version', 'checksum'}} != {k: v for k, v in new.items() if k not in {'version', 'checksum'}}:
        raise ValueError('the package identity or dependencies changed')
    def unrelated(lock):
        return {**lock, 'package': sorted((p for p in lock['package'] if p['name'] != PACKAGE), key=lambda p: (p['name'], p['version'], p.get('source', '')))}
    if unrelated(before) != unrelated(after):
        raise ValueError('the tool update changed an unrelated lock entry')


def extract(data, checksum, directory, release):
    if not re.fullmatch(r'[a-f0-9]{64}', checksum) or hashlib.sha256(data).hexdigest() != checksum:
        raise ValueError('the cargo-audit archive differs from its crates.io checksum')
    prefix = f'cargo-audit-{release}'
    with tarfile.open(fileobj=io.BytesIO(data), mode='r:gz') as archive:
        for member in archive:
            relative = Path(member.name)
            if relative.is_absolute() or '..' in relative.parts or not relative.parts or relative.parts[0] != prefix:
                raise ValueError('the published archive contains an outside path')
            target = directory / relative
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
            elif member.isfile():
                target.parent.mkdir(parents=True, exist_ok=True)
                with archive.extractfile(member) as source, target.open('xb') as output:
                    output.write(source.read())
            else:
                raise ValueError('the audit-tool archive must contain ordinary files and directories')
    return directory / prefix


def install(root):
    metadata = json.loads(download('https://crates.io/api/v1/crates/cargo-audit'))
    release = metadata['crate']['max_stable_version']
    version(release)
    published = [p for p in metadata['versions'] if p['num'] == release and not p['yanked']]
    if len(published) != 1:
        raise ValueError('the selected audit release is missing, ambiguous or withdrawn')
    url = f'https://static.crates.io/crates/cargo-audit/cargo-audit-{release}.crate'
    checksum = published[0]['checksum']
    data = download(url)
    with tempfile.TemporaryDirectory(prefix='cargo-audit-build-') as temporary:
        source = extract(data, checksum, Path(temporary), release)
        lock_file = source / 'Cargo.lock'
        before_bytes = lock_file.read_bytes()
        before = tomllib.loads(before_bytes.decode())
        package = lock_package(before)
        if package is not None and version(package['version']) < FIXED:
            if dt.datetime.now(dt.timezone.utc).date() > REVIEW:
                raise ValueError('the temporary audit-tool lock repair requires its scheduled security review')
            subprocess.run(['cargo', 'update', '--manifest-path', str(source / 'Cargo.toml'), '-p', PACKAGE], cwd=source, check=True)
        after_bytes = lock_file.read_bytes()
        checked_lock_delta(before, tomllib.loads(after_bytes.decode()))
        print(json.dumps({'tool': 'cargo-audit', 'version': release, 'source': url, 'archive_sha256': checksum,
                          'upstream_issue': SOURCE, 'lock_before_sha256': hashlib.sha256(before_bytes).hexdigest(),
                          'lock_after_sha256': hashlib.sha256(after_bytes).hexdigest()}), flush=True)
        subprocess.run(['cargo', 'install', '--locked', '--path', str(source), '--root', str(root)], cwd=source, check=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--root', type=Path, required=True)
    install(parser.parse_args().root)
