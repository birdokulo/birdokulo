// SPDX-License-Identifier: MIT
// The geocoder client against a local server that answers as `birdokulo serve` does (responses taken from it).

import 'dart:convert';
import 'dart:io';

import 'package:birdokulo_sdk/birdokulo_sdk.dart';
import 'package:flutter_test/flutter_test.dart';

const _hit =
    '[{"label":"Bismarckstraße 2, 12345 Musterstadt","street":"Bismarckstraße","housenumbers":["2"],'
    '"missing":[],"postcode":"12345","place":"Musterstadt","district":"Nord","lat":52.0999,"lon":13.1002,'
    '"quality":"exact","score":1.0,"sources":["be","osm"],'
    '"attribution":["Geoportal Berlin / Adressen Berlin, dl-de/zero-2.0","© OpenStreetMap contributors, ODbL 1.0"],'
    '"municipality_key":"11000000","state":"DE-BE","country":"DE"}]';
const _reverse =
    '[{"label":"Bismarckstraße 1, 12345 Musterstadt","street":"Bismarckstraße","housenumbers":["1"],"missing":[],'
    '"range":null,"postcode":"12345","place":"Musterstadt","district":"Nord","lat":52.1001,"lon":13.1001,'
    '"quality":"exact","score":1.0,"sources":["be","osm"],"attribution":["Geoportal Berlin / Adressen Berlin, '
    'dl-de/zero-2.0","© OpenStreetMap contributors, ODbL 1.0"],"municipality_key":null,"state":null,"country":null,'
    '"name":null,"category":null,"distance":13.0}]';
const _named =
    '{"label":"Café am Markt, Musterstraße 1, 12345 Musterstadt","street":"Musterstraße","housenumbers":["1"],'
    '"missing":[],"range":null,"postcode":"12345","place":"Musterstadt","lat":52.1,"lon":13.1,"quality":"name",'
    '"score":0.8,"sources":["osm"],"attribution":[],"name":"Café am Markt","category":"amenity=cafe"}';
const _block =
    '{"label":"Musterstraße 7-9, 12345 Musterstadt","street":"Musterstraße","housenumbers":["7","9"],"missing":[],'
    '"range":{"from":"7","to":"9","step":2},"place":"Musterstadt","lat":52.1,"lon":13.1,"quality":"block",'
    '"score":1.0,"sources":["be"],"attribution":[]}';
const _located =
    '{"lat":52.5,"lon":13.2,"label":"12346, Landkreis Musterland, Brandenburg","areas":{"postcode":"12346",'
    '"district":null,"borough":null,"municipality":null,"municipality_key":null,"county":"Landkreis Musterland",'
    '"county_key":"12099","region":null,"state":"DE-BB","state_name":"Brandenburg","country":"DE",'
    '"country_name":"Deutschland","protected":[{"name":"Nationalpark Musterwald","kind":"national_park",'
    '"title":"Nationalpark"}]},"in_building":false,"address":null,"address_of_building":false,"road":{"name":null,'
    '"number":"A 9","class":"motorway","distance":12.5,"lat":52.5,"lon":13.2,"kilometre":104.5},'
    '"objects":[$_named],"attribution":["© OpenStreetMap contributors, ODbL 1.0"]}';
const _area =
    '{"label":"Landkreis Musterland, Brandenburg","lat":52.2,"lon":13.3,"quality":"area","county":"Landkreis Musterland",'
    '"county_key":"12099","postcode_from_area":false,"bbox":[12.8,51.8,13.8,52.7],"properties":{"fibres":144}}';
const _data =
    '{"version":"0.2.0","files":[{"name":"de.birdokulo","layout":2,"streets":2,"addresses":3}],'
    '"streets":2,"addresses":3,"sources":[{"id":"be","date":"2026-12-01","attribution":"Geoportal Berlin",'
    '"addresses":3}],"names":1,"coverage":[{"state":"DE-BE","kind":"official","addresses":3,"official":3,'
    '"sources":{"be":3}}]}';

void main() {
  late HttpServer server;
  late Geocoder geocoder;
  final requests = <Uri>[];

  setUp(() async {
    requests.clear();
    server = await HttpServer.bind(InternetAddress.loopbackIPv4, 0);
    server.listen((request) async {
      requests.add(request.uri);
      final limit = int.tryParse(request.uri.queryParameters['limit'] ?? '');
      final response = request.response..headers.contentType = ContentType.json;
      if (limit != null && (limit < 1 || limit > 50)) {
        response
          ..statusCode = 422
          ..write('{"error":"the limit must be between 1 and 50"}');
      } else if (request.uri.path == '/api/v1/health') {
        response.write('{"status":"ok"}');
      } else if (request.uri.path == '/api/v1/reverse') {
        response.add(utf8.encode(_reverse));
      } else if (request.uri.path == '/api/v1/locate') {
        response.add(utf8.encode(_located));
      } else if (request.uri.path == '/api/v1/batch') {
        final asked = jsonDecode(
          await utf8.decodeStream(request),
        ) as Map<String, dynamic>;
        response.add(
          utf8.encode(
            jsonEncode({
              'results': [
                for (final i in asked['items'] as List<dynamic>)
                  (i as Map<String, dynamic>).containsKey('q')
                      ? {
                          'hits': jsonDecode(_hit),
                          'located': null,
                          'error': null,
                        }
                      : {
                          'hits': null,
                          'located': jsonDecode(_located),
                          'error': null,
                        },
              ],
            }),
          ),
        );
      } else if (request.uri.path == '/api/v1/data') {
        response.add(utf8.encode(_data));
      } else {
        response.add(utf8.encode(_hit));
      }
      await response.close();
    });
    geocoder = Geocoder(Uri.parse('http://127.0.0.1:${server.port}/'));
  });

  tearDown(() async {
    geocoder.close();
    await server.close(force: true);
  });

  test('locates a point, and many at once', () async {
    final l = await geocoder.locate(
      52.5,
      13.2,
      include: {LocatePart.areas, LocatePart.road},
      categories: ['tourism'],
    );
    expect(requests.single.queryParameters, {
      'lat': '52.5',
      'lon': '13.2',
      'include': 'areas,road',
      'category': 'tourism',
    });
    expect(
      (l.areas!.postcode, l.areas!.municipality, l.areas!.countyKey),
      ('12346', null, '12099'),
    );
    expect(l.areas!.protected.single.kind, 'national_park');
    expect(
      (l.road!.number, l.road!.kilometre, l.address, l.inBuilding),
      ('A 9', 104.5, null, false),
    );
    expect(l.objects.single.name, 'Café am Markt');
    final answers = await geocoder.batch([
      BatchItem.text('Bismarckstraße 2'),
      BatchItem.point(52.5, 13.2),
    ]);
    expect(answers.first.hits!.single.street, 'Bismarckstraße');
    expect(answers.last.located!.label, contains('Musterland'));
    final area = Hit.fromJson(jsonDecode(_area) as Map<String, dynamic>);
    expect(
      (area.quality, area.bbox!.north, area.properties!['fibres']),
      (Quality.area, 52.7, 144),
    );
  });

  test('search returns the hits, typed', () async {
    final hits = await geocoder.search(
      'Bismarckstraße 2 Musterstadt',
      limit: 2,
    );
    expect(requests.single.path, '/api/v1/search');
    expect(requests.single.queryParameters, {
      'q': 'Bismarckstraße 2 Musterstadt',
      'limit': '2',
    });
    final hit = hits.single;
    expect(hit.label, 'Bismarckstraße 2, 12345 Musterstadt');
    expect(hit.quality, Quality.exact);
    expect(hit.lat, 52.0999);
    expect(hit.lon, 13.1002);
    expect(hit.housenumbers, ['2']);
    expect(hit.district, 'Nord');
    expect(hit.attribution, hasLength(2));
    expect(
      (hit.municipalityKey, hit.state, hit.country),
      ('11000000', 'DE-BE', 'DE'),
    );
  });

  test('options, fields, health and data', () async {
    await geocoder.search(
      'Bismarcks',
      complete: true,
      lat: 52.5,
      lon: 13.4,
      bbox: const Bbox(13, 52, 14, 53),
    );
    expect(requests.last.queryParameters, {
      'q': 'Bismarcks',
      'complete': 'true',
      'lat': '52.5',
      'lon': '13.4',
      'bbox': '13.0,52.0,14.0,53.0',
    });
    await geocoder.searchStructured(
      street: 'Bismarckstraße',
      housenumber: '2',
      place: '',
    );
    expect(requests.last.path, '/api/v1/search/structured');
    expect(requests.last.queryParameters, {
      'street': 'Bismarckstraße',
      'housenumber': '2',
    });
    expect(await geocoder.health(), isTrue);
    final data = await geocoder.data();
    expect((data.version, data.sources.single.date), ('0.2.0', '2026-12-01'));
    expect(data.files, ['de.birdokulo']);
    expect(data.coverage.single.sources, {'be': 3});
    expect((data.names, data.coverage.single.kind), (1, 'official'));
  });

  test('reverse gives the nearest addresses with their distance', () async {
    final hits = await geocoder.reverse(52.1, 13.1, limit: 1, radius: 500);
    expect(requests.single.path, '/api/v1/reverse');
    expect(requests.single.queryParameters, {
      'lat': '52.1',
      'lon': '13.1',
      'limit': '1',
      'radius': '500.0',
    });
    expect(hits.single.housenumbers, ['1']);
    expect(hits.single.distance, 13.0);
    expect(hits.single.range, isNull);
  });

  test('named places and blocks', () {
    final named = Hit.fromJson(jsonDecode(_named) as Map<String, dynamic>);
    expect(
      (named.quality, named.name, named.category),
      (Quality.named, 'Café am Markt', 'amenity=cafe'),
    );
    expect(named.distance, isNull);
    final block = Hit.fromJson(jsonDecode(_block) as Map<String, dynamic>);
    expect(
      (block.range?.from, block.range?.to, block.range?.step),
      ('7', '9', 2),
    );
  });

  test('a refused request throws with the server message', () async {
    await expectLater(
      geocoder.search('x', limit: 999),
      throwsA(
        isA<GeocoderException>()
            .having((e) => e.status, 'status', 422)
            .having(
              (e) => e.message,
              'message',
              'the limit must be between 1 and 50',
            ),
      ),
    );
  });

  test('an unknown quality does not break parsing', () {
    expect(Quality.parse('partial_block'), Quality.partialBlock);
    expect(Quality.parse('something_new'), Quality.unknown);
  });
}
