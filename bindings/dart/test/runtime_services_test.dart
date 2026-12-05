// A runtime's resource provider and events are streams that a host answers
// and reads as Dart values, and its transforms are rule tables.

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:maplibre_native/maplibre_native.dart';
import 'package:test/test.dart';

import 'support.dart';

const String styleUrl = 'test://style.json';

const String emptyStyle = '{"version":8,"sources":{},"layers":[]}';

const List<ResourceRoute> testUrls = [
  ResourceRoute(
    kinds: ResourceKinds.none,
    flags: UrlMatchFlags.glob,
    url: 'test://**',
  ),
];

/// Starts the download of an offline region of the style at [styleUrl],
/// which reports its status in `runtime`'s events.
Future<OfflineRegionInfo> download(Runtime runtime) async {
  final region = await runtime.createOfflineRegion(
    const OfflineTilePyramidRegionDefinition(
      styleUrl: styleUrl,
      bounds: LatLngBounds(
        southwest: LatLng(latitude: -10, longitude: -10),
        northeast: LatLng(latitude: 10, longitude: 10),
      ),
      minZoom: 0,
      maxZoom: 0,
      pixelRatio: 1,
      includeIdeographs: false,
    ),
    const [],
  );
  await runtime.setOfflineRegionObserved(
    region.id,
    RuntimeEvents.offlineRegionStatusChanged,
  );
  await runtime.setOfflineRegionDownloadState(
    region.id,
    OfflineRegionDownloadState.active,
  );
  return region;
}

void main() {
  test('a provider serves a download that events report', () async {
    final directory = temporaryDirectory();
    final runtime = Runtime(cachePath: '${directory.path}/cache.db');
    final events = runtime.events();
    final requests = runtime.resourceRequests(routes: testUrls);
    final region = await download(runtime);

    final requested = await requests.first;
    expect(requested.info.requestedUrl, styleUrl);
    expect(requested.info.kind, ResourceKind.style);
    requested.request.complete(
      ResourceResponse(
        status: ResourceResponseStatus.ok,
        errorReason: ResourceErrorReason.other,
        bytes: utf8.encode(emptyStyle),
        mustRevalidate: false,
        noStore: false,
      ),
    );

    final event = await events.firstWhere(
      (event) => switch (event.payload) {
        RuntimeEventOfflineRegionStatus(:final regionId, :final status) =>
          regionId == region.id && status.complete,
        _ => false,
      },
    );
    expect(event.eventType, RuntimeEventType.offlineRegionStatusChanged);
    expect(event.source, isNull);
    expect(event.generation, 0);
    await runtime.release();
  });

  test('rule tables rewrite the requests that they match', () async {
    final server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    addTearDown(server.close);
    final requests = StreamIterator(server);
    final runtime = Runtime();
    final map = await runtime
        .createMap(initialExtent: wide, mapMode: MapMode.static)
        .ready;
    await runtime.setResourceTransform(
      const ResourceTransformRules(
        rules: [
          ResourceTransformRule(
            kinds: ResourceKinds.style,
            flags: UrlMatchFlags.glob,
            url: 'http://127.0.0.1*/**',
            parameters: [UrlQueryParameter(name: 'key', value: 'a b')],
          ),
        ],
      ),
    );
    await runtime.setHttpHeaderTransform(
      const HttpHeaderRules(
        rules: [
          HttpHeaderRule(
            kinds: ResourceKinds.all,
            flags: UrlMatchFlags.glob,
            url: 'http://127.0.0.1*/**',
            headers: [HttpHeader(name: 'X-Test', value: 'yes')],
          ),
        ],
      ),
    );
    // The style loads once the server answers.
    final loaded = map.setStyleUrl(
      'http://127.0.0.1:${server.port}/style.json',
    );
    expect(await requests.moveNext(), isTrue);
    final request = requests.current;
    expect(request.uri.path, '/style.json');
    expect(request.uri.queryParameters, {'key': 'a b'});
    expect(request.headers.value('X-Test'), 'yes');
    request.response.write(emptyStyle);
    await request.response.close();
    await loaded;
    await runtime.clearResourceTransform();
    await runtime.clearHttpHeaderTransform();
    await map.release();
    await runtime.release();
  });

  test('a rule that the library refuses fails its command', () async {
    final runtime = Runtime();
    await expectLater(
      runtime.setResourceTransform(
        const ResourceTransformRules(
          rules: [
            ResourceTransformRule(
              kinds: ResourceKinds(1 << 20),
              flags: UrlMatchFlags.glob,
              url: 'test://**',
              parameters: [],
            ),
          ],
        ),
      ),
      throwsA(isA<InvalidArgumentException>()),
    );
    await runtime.release();
  });
}
