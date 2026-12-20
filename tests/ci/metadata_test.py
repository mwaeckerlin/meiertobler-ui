"""Regressions for image selection, rebuild decisions and preservation of old tags."""
import datetime as dt
import hashlib
import json
from pathlib import Path
import tempfile
import types
import unittest
from unittest.mock import patch

import metadata


class MetadataTest(unittest.TestCase):
    def setUp(self):
        self.now = dt.datetime(2026, 12, 4, 12, 0, tzinfo=dt.timezone.utc)
        self.record = {
            metadata.PARENTS: json.dumps({'example/base:latest': 'sha256:current'}),
            metadata.DOWNLOADS: json.dumps({'https://example.test/tool': 'etag:current'}),
        }

    def previous(self, age=dt.timedelta(days=1), **changed):
        labels = dict(self.record)
        labels[metadata.BUILT] = (self.now - age).isoformat()
        labels.update(changed)
        return {'example/app:latest': {'created': '2026-01-01T00:00:00Z', 'config': {'Labels': labels}}}

    def reasons(self, event='schedule', actor='github-actions[bot]', forced=False, previous=None, missing=(), days=7):
        return metadata.rebuild_reasons(event, actor, forced, self.record,
                                        self.previous() if previous is None else previous,
                                        missing, self.now, days)

    def test_unchanged_recent_scheduled_images_do_not_build(self):
        self.assertEqual(self.reasons(), [])
        self.assertEqual(self.reasons(event='workflow_dispatch'), [])

    def test_push_and_human_dispatch_build_even_with_unchanged_images(self):
        self.assertTrue(self.reasons(event='push', actor='owner'))
        self.assertTrue(self.reasons(event='workflow_dispatch', actor='owner'))
        self.assertTrue(self.reasons(forced=True))

    def test_periodic_rebuild_includes_the_exact_age_boundary(self):
        self.assertEqual(self.reasons(previous=self.previous(dt.timedelta(days=7, microseconds=-1))), [])
        self.assertTrue(self.reasons(previous=self.previous(dt.timedelta(days=7))))
        self.assertTrue(self.reasons(previous=self.previous(dt.timedelta(days=2)), days=2))

    def test_missing_image_or_missing_source_labels_requires_build(self):
        self.assertTrue(self.reasons(previous={'example/app:latest': None}))
        self.assertTrue(self.reasons(previous={'example/app:latest': {'config': {'Labels': {}}}}))

    def test_parent_and_download_changes_require_build_independently(self):
        for kind in (metadata.PARENTS, metadata.DOWNLOADS):
            with self.subTest(kind=kind):
                previous = self.previous(**{kind: '{}'})
                self.assertTrue(self.reasons(previous=previous))

    def test_missing_current_version_requires_build(self):
        self.assertTrue(self.reasons(missing=['example/app:1.2.3']))

    def test_image_times_preserve_fractions_and_use_utc_calendar_days(self):
        self.assertEqual(metadata.timestamp('2026-12-01T00:30:00+02:00'),
                         dt.datetime(2026, 11, 30, 22, 30, tzinfo=dt.timezone.utc))
        self.assertEqual(metadata.timestamp('2026-12-01T00:00:00.123456Z').microsecond, 123456)
        for invalid in ['2026-02-30T00:00:00Z', '2026-13-01T00:00:00Z', '2026-12-01T00:00:00Zjunk']:
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                metadata.timestamp(invalid)

    def test_tags_preserve_latest_named_image_version_and_utc_day(self):
        services = {
            'app': {'build': {'context': '/work/app'}, 'image': 'example/app'},
            'variant': {'build': {'context': '/work/app'}, 'image': 'registry.test:5000/example/app:variant'},
            'database': {'image': 'postgres:latest'},
            'submodule': {'build': {'context': '/work/app/vendor/service'}, 'image': 'example/foreign'},
        }
        result = metadata.publication(services, ['vendor/service'], '1.2.3', self.now, '42', '/work/app')
        self.assertEqual([entry['service'] for entry in result], ['app', 'variant'])
        self.assertEqual(result[0]['tags'], ['example/app:latest', 'example/app:20261204',
                                           'example/app:1.2.3', 'example/app:1.2.3-20261204'])
        self.assertEqual(result[0]['staging'], 'example/app:latest-run42')
        self.assertEqual(result[1]['tags'], ['registry.test:5000/example/app:variant',
                                           'registry.test:5000/example/app:variant-20261204',
                                           'registry.test:5000/example/app:variant-1.2.3',
                                           'registry.test:5000/example/app:variant-1.2.3-20261204'])
        late = dt.datetime(2026, 12, 4, 0, 30, tzinfo=dt.timezone(dt.timedelta(hours=2)))
        self.assertEqual(metadata.publication(services, ['vendor/service'], None, late, '43', '/work/app')[0]['tags'][1],
                         'example/app:20261203')

    def test_duplicate_image_is_published_once_and_no_own_build_is_refused(self):
        services = {name: {'build': {'context': '/work'}, 'image': 'example/app'} for name in ['a', 'b']}
        self.assertEqual(len(metadata.publication(services, [], '1.2.3', self.now, '42', '/work')), 1)
        with self.assertRaisesRegex(ValueError, 'no image'):
            metadata.publication({'db': {'image': 'postgres'}}, [], None, self.now, '42', '/work')

    def test_parent_selection_expands_arguments_and_skips_stages_and_own_images(self):
        dockerfile = '''ARG BASE=example/base
FROM ${BASE} AS compiler
COPY --from=example/assets /files /files
FROM compiler AS frontend-build
FROM frontend-build AS build
COPY --from=0 /files /files
FROM scratch
COPY --from=build /app /app
ADD https://example.test/source.tar.gz /src
RUN curl https://example.test/tool -o /tool
'''
        services = {'app': {'image': 'example/app', 'build': {'dockerfile_inline': dockerfile}}}
        parents, downloads = metadata.source_references(services, '/work')
        self.assertEqual(parents, {'example/base:latest', 'example/assets:latest'})
        self.assertEqual(downloads, {'https://example.test/source.tar.gz', 'https://example.test/tool'})

    def test_registry_inspection_failure_is_not_an_absent_manifest(self):
        denied = types.SimpleNamespace(returncode=1, stdout=b'', stderr=b'authentication required')
        with patch.object(metadata.subprocess, 'run', return_value=denied):
            with self.assertRaisesRegex(RuntimeError, 'cannot be inspected'):
                metadata.manifest('example/private:latest')
        missing = types.SimpleNamespace(returncode=1, stdout=b'', stderr=b'ERROR: docker.io/example/missing:latest: not found')
        with patch.object(metadata.subprocess, 'run', return_value=missing):
            self.assertIsNone(metadata.manifest('example/missing:latest'))

    def test_unrelated_not_found_errors_never_authorize_a_missing_image(self):
        for reason in [b'docker: buildx not found',
                       b'ERROR: request failed: DNS host not found',
                       b'ERROR: docker.io/example/other:latest: not found',
                       b'ERROR: docker.io/example/missing:latest: not found\nTLS certificate verification failed']:
            with self.subTest(reason=reason), patch.object(metadata.subprocess, 'run', return_value=types.SimpleNamespace(returncode=1, stdout=b'', stderr=reason)):
                with self.assertRaisesRegex(RuntimeError, 'cannot be inspected'):
                    metadata.manifest('example/missing:latest')

    def test_image_index_resolves_a_pinned_reference_without_corrupting_repository(self):
        index = json.dumps({'manifests': [{'platform': {'architecture': 'amd64'}, 'digest': 'sha256:child'}]}).encode()
        with patch.object(metadata, 'manifest', return_value=index), patch.object(metadata, 'command') as inspect:
            inspect.return_value = types.SimpleNamespace(stdout='{"created":"2026-12-01T00:00:00Z"}')
            metadata.image_config('registry.test:5000/example/app@sha256:index')
            self.assertEqual(inspect.call_args.args[0][4], 'registry.test:5000/example/app@sha256:child')

    def test_archive_preserves_the_exact_old_digest_under_its_utc_creation_day(self):
        raw = b'{"schemaVersion":2,"manifests":[]}'
        digest = 'sha256:' + hashlib.sha256(raw).hexdigest()
        plan = {'revision': 'a' * 40, 'build': True, 'publish': [{
            'tags': ['example/app:latest', 'example/app:20261204'], 'base': 'latest', 'repository': 'example/app',
        }]}
        with tempfile.TemporaryDirectory() as directory:
            file = Path(directory) / 'rebuild.json'
            file.write_text(json.dumps(plan))
            for created, day in [('2026-12-01T01:02:03Z', '20261201'), ('2026-12-01T00:30:00+02:00', '20261130')]:
                with self.subTest(created=created), patch.dict(metadata.os.environ, {'GITHUB_SHA': 'a' * 40}), \
                        patch.object(metadata, 'manifest', side_effect=[raw, None]), \
                        patch.object(metadata, 'image_config', return_value={'created': created}) as config, \
                        patch.object(metadata, 'command') as publish:
                    metadata.archive(file)
                    config.assert_called_once_with('example/app@' + digest)
                    publish.assert_called_once_with(['docker', 'buildx', 'imagetools', 'create', '-t',
                                                     'example/app:' + day, 'example/app@' + digest])

            with patch.dict(metadata.os.environ, {'GITHUB_SHA': 'a' * 40}), \
                    patch.object(metadata, 'manifest', return_value=raw), \
                    patch.object(metadata, 'image_config', return_value={'created': '2026-02-30T00:00:00Z'}), \
                    patch.object(metadata, 'command') as publish:
                with self.assertRaises(ValueError):
                    metadata.archive(file)
                publish.assert_not_called()

    def test_verify_rejects_a_foreign_commit_before_registry_or_compose_access(self):
        with tempfile.TemporaryDirectory() as directory:
            file = Path(directory) / 'rebuild.json'
            file.write_text(json.dumps({'revision': 'a' * 40}))
            with patch.dict(metadata.os.environ, {'GITHUB_SHA': 'b' * 40}), patch.object(metadata, 'compose_services') as compose:
                with self.assertRaisesRegex(ValueError, 'another commit'):
                    metadata.verify(file)
                compose.assert_not_called()


class PinnedVerificationTest(unittest.TestCase):
    def setUp(self):
        self.parent = 'registry.test:5000/example/base:latest'
        self.other = 'example/assets:latest'
        self.url = 'https://example.test/tool'
        self.parent_bytes = b'{"schemaVersion":2,"manifests":[]}'
        digest = 'sha256:' + hashlib.sha256(self.parent_bytes).hexdigest()
        self.pinned = f'registry.test:5000/example/base@{digest}'
        self.literal = f'{self.parent}@{digest}'
        self.manifests = {
            self.parent: self.parent_bytes, self.other: b'assets',
            self.pinned: self.parent_bytes, self.literal: self.parent_bytes,
        }
        self.inspect = self.enterContext(patch.object(metadata, 'manifest', side_effect=self.manifests.get))
        self.download = self.enterContext(patch.object(metadata, 'download_identity', return_value='etag:current'))
        services = {'app': {'image': 'example/app', 'build': {'dockerfile_inline': f'''
FROM {self.parent}
COPY --from={self.other} /assets /assets
COPY --from={self.literal} /pinned /pinned
ADD {self.url} /tool
'''}}}
        self.enterContext(patch.object(metadata, 'compose_services', return_value=services))
        revision = 'a' * 40
        self.enterContext(patch.dict(metadata.os.environ, {'GITHUB_SHA': revision}))
        self.plan = Path(self.enterContext(tempfile.TemporaryDirectory())) / 'rebuild.json'
        self.plan.write_text(json.dumps({'revision': revision, 'publish': [{'service': 'app'}],
                                         'record': metadata.source_record(services, '/work')}))
        self.inspect.reset_mock()

    def test_verify_checks_planned_bytes_instead_of_a_moved_pinned_tag(self):
        self.manifests[self.parent] = b'new image index'
        metadata.verify(self.plan, [self.parent, self.literal])
        self.assertEqual({call.args[0] for call in self.inspect.call_args_list}, {self.other, self.pinned, self.literal})
        with self.assertRaisesRegex(ValueError, 'changed after planning'):
            metadata.verify(self.plan)

    def test_verify_rejects_missing_or_wrong_bytes_at_the_recorded_digest(self):
        for data in [None, b'wrong image index']:
            with self.subTest(data=data), self.assertRaisesRegex(ValueError, 'recorded image'):
                self.manifests[self.pinned] = data
                metadata.verify(self.plan, [self.parent])

    def test_verify_still_checks_unpinned_parents_and_downloads(self):
        self.manifests[self.other] = b'new assets'
        with self.assertRaisesRegex(ValueError, 'changed after planning'):
            metadata.verify(self.plan, [self.parent])
        self.manifests[self.other] = b'assets'
        self.download.return_value = 'etag:new'
        with self.assertRaisesRegex(ValueError, 'changed after planning'):
            metadata.verify(self.plan, [self.parent])

    def test_verify_rejects_unplanned_or_invalid_pins(self):
        for pins in [['example/unplanned:latest'], 'not a list', [42], None]:
            with self.subTest(pins=pins), self.assertRaisesRegex(ValueError, 'pinned parent'):
                metadata.verify(self.plan, pins)
        self.inspect.assert_not_called()


if __name__ == '__main__':
    unittest.main()
