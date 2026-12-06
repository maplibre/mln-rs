// tools/binding-gen's fixture binding, the emitter's snapshot of the shapes
// that the C API's surface lacks, compiles with the package's runtime, and
// its values work without the fixture's library, which the package doesn't
// link: the fixture's exports run in tools/binding-gen/fixture's tests.

import 'package:test/test.dart';

import 'fixture/api.dart' as fixture;

void main() {
  test('the fixture binding compiles, and its values work', () {
    const status = fixture.MapStatus(
      surface: fixture.LatLng(latitude: 1, longitude: 2),
    );
    final name = switch (status.surface) {
      fixture.LatLng(:final latitude) => 'at $latitude',
      fixture.DetachedSurface() => 'detached',
    };
    expect(name, 'at 1.0');
    expect(
      const fixture.RewriteRules(
        rules: [
          fixture.RewriteRule(
            prefix: 'a',
            parameters: [fixture.QueryParameter(name: 'n', value: 'v')],
          ),
        ],
      ),
      fixture.RewriteRules(
        rules: [
          fixture.RewriteRule(
            prefix: 'a',
            parameters: [
              for (final name in ['n'])
                fixture.QueryParameter(name: name, value: 'v'),
            ],
          ),
        ],
      ),
    );
    expect(
      fixture.LogSeverities.all.contains(fixture.LogSeverities.error),
      isTrue,
    );
    expect(fixture.CacheDatabaseOperation.reset.name, 'reset');
    expect(const fixture.ImageId(3).value, 3);
    expect(const fixture.CameraOptions().padding, const fixture.Edges());
  });
}
