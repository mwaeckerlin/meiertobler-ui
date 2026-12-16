"""Keep the image-source checks and publication tags used by the family workflow.

The source-selection and rebuild rules follow mwaeckerlin/scratch's docker-image
workflow. This caller separates building, testing and publishing the same images.
"""
import datetime as dt
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import urllib.error
import urllib.parse
import urllib.request


PARENTS = 'org.mwaeckerlin.parents'
DOWNLOADS = 'org.mwaeckerlin.downloads'
BUILT = 'org.mwaeckerlin.built'
VARIABLE = re.compile(r'\$\{(\w+)(?::-([^}]*))?\}|\$(\w+)')
URL = re.compile(r'''https?://[^\s'"`;|&()<>]+''')
GIT = re.compile(r'(https?://[^#]+\.git)(?:#([^:]*))?(?::.*)?')
REBUILD_DAYS = 7


def command(args, *, check=True):
    result = subprocess.run(args, capture_output=True, text=True)
    if check and result.returncode:
        raise RuntimeError(f'{args[0]} failed: {result.stderr.strip()}')
    return result


def manifest(reference):
    result = subprocess.run(['docker', 'buildx', 'imagetools', 'inspect', reference, '--raw'], capture_output=True)
    if result.returncode == 0:
        return result.stdout
    reason = result.stderr.decode(errors='replace').strip()
    # buildx reports an absent registry manifest against its canonical reference. A missing
    # executable, DNS failure or an unrelated "not found" remains an inspection failure.
    first = reference.split('/', 1)[0]
    canonical = reference
    if '/' not in reference:
        canonical = 'docker.io/library/' + reference
    elif '.' not in first and ':' not in first and first != 'localhost':
        canonical = 'docker.io/' + reference
    names = {reference, canonical}
    patterns = [re.compile(r'(?:ERROR:\s*)?' + re.escape(name) + r':\s*not found') for name in names]
    lines = [line.strip() for line in reason.splitlines() if line.strip()]
    if lines and all(any(pattern.fullmatch(line) for pattern in patterns) for line in lines):
        return None
    raise RuntimeError(f'{reference} cannot be inspected: {reason}')


def image_config(reference):
    raw = manifest(reference)
    if raw is None:
        return None
    entries = [item for item in json.loads(raw).get('manifests', [])
               if item.get('platform', {}).get('architecture') not in (None, 'unknown')]
    if entries:
        reference = image_repository(reference) + '@' + entries[0]['digest']
    return json.loads(command(['docker', 'buildx', 'imagetools', 'inspect', reference,
                               '--format', '{{json .Image}}']).stdout)


def normalize(reference):
    name = reference.split('@', 1)[0]
    return reference if '@' in reference or ':' in name.rsplit('/', 1)[-1] else reference + ':latest'


def image_repository(reference):
    name = reference.split('@', 1)[0]
    return name.rsplit(':', 1)[0] if ':' in name.rsplit('/', 1)[-1] else name


def expand(value, scope):
    def replacement(match):
        name = match.group(1) or match.group(3)
        return scope.get(name) or (match.group(2) if match.group(2) is not None else match.group(0))
    return VARIABLE.sub(replacement, value)


def instructions(text):
    current = ''
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith('#'):
            continue
        if line.endswith('\\'):
            current += line[:-1] + ' '
            continue
        words = (current + line).split(None, 1)
        current = ''
        yield words[0].upper(), words[1] if len(words) > 1 else ''
    if current.strip():
        words = current.split(None, 1)
        yield words[0].upper(), words[1] if len(words) > 1 else ''


def publication(services, submodules, version, now, run_id, root):
    """Select the caller's own build services and retain its existing default tags."""
    day = now.astimezone(dt.timezone.utc).strftime('%Y%m%d')
    published = []
    seen = set()
    for service, model in sorted(services.items()):
        if 'build' not in model or not model.get('image'):
            continue
        context = os.path.relpath(model['build'].get('context', root), root)
        if any(context == submodule or context.startswith(submodule + '/') for submodule in submodules):
            continue
        image = normalize(model['image'])
        if '@' in image:
            raise ValueError(f'{service}: a built image needs a publication tag')
        if image in seen:
            continue
        seen.add(image)
        repository, base = image.rsplit(':', 1)
        tags = [image, f'{repository}:{day}' if base == 'latest' else f'{image}-{day}']
        if version:
            named = version if base == 'latest' else f'{base}-{version}'
            tags.extend([f'{repository}:{named}', f'{repository}:{named}-{day}'])
        published.append({'service': service, 'image': image, 'repository': repository, 'base': base,
                          'tags': tags, 'staging': f'{repository}:{base}-run{run_id}'})
    if not published:
        raise ValueError('the compose file builds no image of this repository')
    return published


def source_references(services, root):
    own = {normalize(model['image']) for model in services.values() if 'build' in model and model.get('image')}
    parents, downloads = set(), set()
    for service in services.values():
        if 'build' not in service:
            continue
        build = service['build']
        if 'dockerfile_inline' in build:
            text = build['dockerfile_inline']
        else:
            dockerfile = Path(build.get('context', root)) / build.get('dockerfile', 'Dockerfile')
            text = dockerfile.read_text()
        args = {key: str(value) for key, value in (build.get('args') or {}).items() if value is not None}
        scope, stages, started = dict(args), set(), False
        for keyword, arguments in instructions(text):
            references, stage = [], None
            if keyword == 'ARG' and not started:
                for definition in arguments.split():
                    key, given, default = definition.partition('=')
                    if given and key not in args:
                        scope[key] = default.strip('"\'')
            elif keyword == 'FROM':
                started = True
                words = [word for word in arguments.split() if not word.startswith('--')]
                references = [expand(words[0], scope)]
                if len(words) == 3 and words[1].lower() == 'as':
                    stage = words[2].lower()
            elif keyword in ('COPY', 'ADD'):
                references = [expand(word[len('--from='):], scope) for word in arguments.split() if word.startswith('--from=')]
            for reference in references:
                if reference.lower() in stages or reference == 'scratch' or reference.isdigit():
                    continue
                if '$' not in reference and normalize(reference) not in own:
                    parents.add(normalize(reference))
            if stage:
                stages.add(stage)
            if keyword == 'ADD' or (keyword == 'RUN' and re.search(r'\b(wget|curl)\b', arguments)):
                downloads.update(url for url in URL.findall(arguments) if '$' not in url)
    return parents, downloads


class Unfollowed(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def download_identity(url):
    git = GIT.fullmatch(url)
    if git:
        repository, ref = git.group(1), git.group(2) or 'HEAD'
        if re.fullmatch(r'[0-9a-f]{40}', ref):
            return 'commit ' + ref
        if ref.startswith('-'):
            return None
        try:
            result = subprocess.run(['git', 'ls-remote', repository, ref], capture_output=True, text=True, timeout=60)
        except subprocess.TimeoutExpired:
            return None
        if result.returncode:
            return None
        found = dict(reversed(line.split('\t', 1)) for line in result.stdout.splitlines() if '\t' in line)
        for name in (f'refs/heads/{ref}', f'refs/tags/{ref}^{{}}', f'refs/tags/{ref}', ref):
            if name in found:
                return 'commit ' + found[name]
        return None
    opener = urllib.request.build_opener(Unfollowed)
    address = url
    for _ in range(10):
        try:
            response = opener.open(urllib.request.Request(address, method='HEAD'), timeout=30)
            status, headers = response.status, response.headers
            response.close()
        except urllib.error.HTTPError as error:
            status, headers = error.code, error.headers
        except (urllib.error.URLError, OSError):
            return None
        if 300 <= status < 400 and headers.get('Location'):
            target = urllib.parse.urljoin(address, headers['Location'])
            if '/releases/latest' in urllib.parse.urlsplit(address).path:
                return 'release ' + target
            address = target
            continue
        if status >= 400:
            return None
        return headers.get('ETag') or headers.get('Last-Modified')
    return None


def source_record(services, root, *, pinned_parents=None):
    parents, downloads = source_references(services, root)
    pinned_parents = pinned_parents or {}
    if pinned_parents.keys() - parents:
        raise ValueError('a pinned parent is not used by the selected services')
    result = {PARENTS: {}, DOWNLOADS: {}}
    for parent in sorted(parents):
        digest = pinned_parents.get(parent)
        reference = parent
        if digest is not None and '@' not in parent:
            reference = f'{image_repository(parent)}@{digest}'
        raw = manifest(reference)
        if raw is None:
            source = 'parent image' if digest is None else 'recorded image'
            raise ValueError(f'the {source} {reference} is not published')
        actual = 'sha256:' + hashlib.sha256(raw).hexdigest()
        if digest is not None and actual != digest:
            raise ValueError(f'the recorded image {reference} returned bytes with digest {actual}')
        result[PARENTS][parent] = actual
    for url in sorted(downloads):
        identity = download_identity(url)
        if identity:
            result[DOWNLOADS][url] = identity
        else:
            print(f'{url}: no download identity; the periodic package rebuild covers it')
    return {kind: json.dumps(values, separators=(',', ':'), sort_keys=True) for kind, values in result.items()}


def timestamp(value):
    """Read the complete stored time, preserving its fraction and normalizing to UTC."""
    stamp = re.fullmatch(r'([0-9-]+T[0-9:]+(?:\.[0-9]+)?)(Z|[+-][0-9:]+)?', value)
    if stamp is None:
        raise ValueError('the image has no valid build time')
    zone = stamp.group(2) if stamp.group(2) not in (None, 'Z') else '+00:00'
    return dt.datetime.fromisoformat(stamp.group(1) + zone).astimezone(dt.timezone.utc)


def rebuild_reasons(event, actor, forced, current, published, missing_versions, now, days=REBUILD_DAYS):
    """Pure rebuild decision, shared by planning and its regression cases."""
    if forced:
        return [f'a {event} run with build=true always builds']
    if event != 'schedule' and not (event == 'workflow_dispatch' and actor == 'github-actions[bot]'):
        return [f'a {event} run always builds']
    reasons = []
    for name, image in published.items():
        if image is None:
            reasons.append(f'{name} is not published yet')
            continue
        labels = (image.get('config') or {}).get('Labels') or {}
        if PARENTS not in labels:
            reasons.append(f'{name} carries no record of its sources')
            continue
        age = now - timestamp(labels.get(BUILT) or image['created'])
        if age >= dt.timedelta(days=days):
            reasons.append(f'{name} was built {age.days} days ago, the limit is {days:g} days')
        for kind in (PARENTS, DOWNLOADS):
            recorded = json.loads(labels.get(kind) or '{}')
            for source, value in json.loads(current[kind]).items():
                if recorded.get(source) != value:
                    reasons.append(f'{source} changed since {name} was built')
    reasons.extend(f'{tag}, the version of this commit, is not published yet' for tag in missing_versions)
    return reasons


def compose_services():
    return json.loads(command(['docker', 'compose', 'config', '--format', 'json']).stdout).get('services', {})


def submodules():
    if not Path('.gitmodules').exists():
        return []
    result = command(['git', 'config', '--file', '.gitmodules', '--get-regexp', r'\.path$'], check=False)
    if result.returncode not in (0, 1):
        raise ValueError('the submodule paths cannot be read')
    return [line.split(' ', 1)[1] for line in result.stdout.splitlines() if ' ' in line]


def plan(destination):
    now = dt.datetime.now(dt.timezone.utc)
    run_id = os.environ.get('GITHUB_RUN_ID', '')
    revision = os.environ.get('GITHUB_SHA', '')
    if not run_id.isdigit() or not re.fullmatch(r'[a-f0-9]{40}', revision):
        raise ValueError('planning requires the current Actions run ID and commit SHA')
    days = float(os.environ.get('REBUILD_DAYS') or REBUILD_DAYS)
    if not 0 < days < float('inf'):
        raise ValueError('REBUILD_DAYS must be a positive finite number')
    services = compose_services()
    version = json.loads(Path('package.json').read_text()).get('version')
    published = publication(services, submodules(), version, now, run_id, os.getcwd())
    own_services = {entry['service']: services[entry['service']] for entry in published}
    record = source_record(own_services, os.getcwd())
    event = os.environ.get('GITHUB_EVENT_NAME', '')
    actor = os.environ.get('GITHUB_ACTOR', '')
    forced = False
    if os.environ.get('GITHUB_EVENT_PATH'):
        forced = json.loads(Path(os.environ['GITHUB_EVENT_PATH']).read_text()).get('inputs', {}).get('build') in ('true', True)
    scheduled = event == 'schedule' or (event == 'workflow_dispatch' and actor == 'github-actions[bot]')
    previous = {entry['tags'][0]: image_config(entry['tags'][0]) for entry in published} if scheduled and not forced else {}
    missing = []
    if scheduled and not forced and version:
        for entry in published:
            tag = version if entry['base'] == 'latest' else f'{entry["base"]}-{version}'
            named = f'{entry["repository"]}:{tag}'
            if manifest(named) is None:
                missing.append(named)
    reasons = rebuild_reasons(event, actor, forced, record, previous, missing, now, days)
    result = {'build': bool(reasons), 'record': record, 'publish': published, 'version': version,
              'date': now.strftime('%Y%m%d'), 'revision': revision, 'built': now.isoformat(), 'rebuild_days': days, 'reasons': reasons}
    target = Path(destination)
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(json.dumps(result, indent=2) + '\n')
    if os.environ.get('GITHUB_OUTPUT'):
        with open(os.environ['GITHUB_OUTPUT'], 'a') as output:
            output.write(f'build={str(result["build"]).lower()}\n')
    for reason in reasons:
        print('build:', reason)
    if not reasons:
        print(f'no build: image sources are unchanged; package rebuild after {days:g} days')


def verify(filename, pinned=()):
    recorded = json.loads(Path(filename).read_text())
    if recorded['revision'] != os.environ.get('GITHUB_SHA'):
        raise ValueError('the build plan belongs to another commit')
    record = recorded['record']
    if not isinstance(pinned, (list, tuple)) or any(not isinstance(parent, str) for parent in pinned):
        raise ValueError('pinned parents must be a JSON list of image references')
    planned = json.loads(record[PARENTS])
    pins = {}
    for parent in pinned:
        digest = planned.get(parent)
        if not isinstance(digest, str) or not re.fullmatch(r'sha256:[a-f0-9]{64}', digest):
            raise ValueError(f'pinned parent {parent} has no recorded digest')
        pins[parent] = digest
    services = compose_services()
    selected = {entry['service']: services[entry['service']] for entry in recorded['publish']}
    if source_record(selected, os.getcwd(), pinned_parents=pins) != record:
        raise ValueError('image parents or downloads changed after planning; no image may be published from this plan')


def archive(filename):
    recorded = json.loads(Path(filename).read_text())
    if recorded['revision'] != os.environ.get('GITHUB_SHA') or not recorded['build']:
        raise ValueError('archiving requires the active build plan')
    for entry in recorded['publish']:
        current = entry['tags'][0]
        raw = manifest(current)
        if raw is None:
            continue
        digest = 'sha256:' + hashlib.sha256(raw).hexdigest()
        source = f'{entry["repository"]}@{digest}'
        image = image_config(source)
        if not image:
            raise ValueError(f'{current} has no readable image configuration')
        config = image if 'created' in image else next(iter(image.values()))
        day = timestamp(config['created']).strftime('%Y%m%d')
        dated = f'{entry["repository"]}:{day}' if entry['base'] == 'latest' else f'{current}-{day}'
        if dated in entry['tags'] or manifest(dated) is not None:
            continue
        # Preserve the exact old manifest, even if its mutable tag changes between the two calls.
        print('keep', source, 'as', dated)
        command(['docker', 'buildx', 'imagetools', 'create', '-t', dated, source])


if __name__ == '__main__':
    try:
        if len(sys.argv) not in (3, 4) or sys.argv[1] not in ('plan', 'verify', 'archive') or (len(sys.argv) == 4 and sys.argv[1] != 'verify'):
            raise ValueError('usage: metadata.py plan|verify|archive <rebuild.json> [pinned-parent JSON list for verify]')
        if len(sys.argv) == 4:
            verify(sys.argv[2], json.loads(sys.argv[3]))
        else:
            {'plan': plan, 'verify': verify, 'archive': archive}[sys.argv[1]](sys.argv[2])
    except (OSError, RuntimeError, ValueError, KeyError) as error:
        print(f'image metadata: {error}', file=sys.stderr)
        sys.exit(1)
