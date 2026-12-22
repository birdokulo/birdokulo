// SPDX-License-Identifier: MIT
// The client of the birdokulo geocoder's API (`birdokulo serve`, /api/v1), as api/openapi.json describes it – with
// dart:io's HttpClient, no packages.

import 'dart:convert';
import 'dart:io';

/// How good a result is (the API's `QualityView`); [named] is a named place (`name` in the API – an enum's `name` is
/// taken in Dart); [unknown] for a value a newer server may send.
enum Quality {
  exact,
  block,
  partialBlock,
  interpolated,
  street,
  place,
  named,

  /// An area found by its name, or – reverse, with no address near – what the point lies in. Since 0.4.
  area,

  /// The query is a coordinate: that point. Since 0.4.
  point,

  /// The crossing of two streets. Since 0.4.
  crossing,

  /// A kilometre of a motorway. Since 0.4.
  kilometre,
  unknown;

  static Quality parse(String? value) => switch (value) {
    'exact' => exact,
    'block' => block,
    'partial_block' => partialBlock,
    'interpolated' => interpolated,
    'street' => street,
    'place' => place,
    'name' => named,
    'area' => area,
    'point' => point,
    'crossing' => crossing,
    'kilometre' => kilometre,
    _ => unknown,
  };
}

/// A block of house numbers as asked (`7-9`): the first, the last, and the step between them – 2 where both are on
/// the same side of the street, else 1.
class HouseRange {
  final String from;
  final String to;
  final int step;

  const HouseRange({required this.from, required this.to, required this.step});
}

/// One result of a search: the address, its coordinate (WGS 84) and how good it is.
class Hit {
  /// The address in one line.
  final String label;
  final String street;

  /// The house numbers found, and those asked for and not found.
  final List<String> housenumbers;
  final List<String> missing;
  final String? postcode;
  final String place;
  final String? district;
  final double lat;
  final double lon;
  final Quality quality;

  /// 0 to 1, for ranking.
  final double score;

  /// Where the found addresses come from: `osm` or an official source; `interpolated` first where the coordinate is
  /// estimated from neighbouring houses.
  final List<String> sources;

  /// What the sources' licences ask a client to show with the result.
  final List<String> attribution;

  /// The municipality's official key – in Germany the *Amtlicher Gemeindeschlüssel*, 8 digits –, where known.
  final String? municipalityKey;

  /// The state as an ISO 3166-2 code (`DE-BE`), where known.
  final String? state;

  /// The country as an ISO 3166-1 code (`DE`), where known.
  final String? country;

  /// For a block asked for (`7-9`): its first and last number and the step.
  final HouseRange? range;

  /// A named place's name (quality [Quality.named]).
  final String? name;

  /// A named place's category, as OpenStreetMap's tag (`tourism=attraction`).
  final String? category;

  /// Reverse geocoding: metres from the point asked for.
  final double? distance;

  /// The county (*Landkreis*), or the city that is one, and its official key; null without a geo file. Since 0.4.
  final String? county;
  final String? countyKey;

  /// Whether [postcode] is that of the postcode area the coordinate lies in, because the source has none. Since 0.4.
  final bool postcodeFromArea;

  /// The box of an area found by its name. Since 0.4.
  final Bbox? bbox;

  /// The properties of an object the server's operator loaded, as in their GeoJSON. Since 0.4.
  final Map<String, dynamic>? properties;

  const Hit({
    required this.label,
    required this.street,
    required this.housenumbers,
    required this.missing,
    required this.postcode,
    required this.place,
    required this.district,
    required this.lat,
    required this.lon,
    required this.quality,
    required this.score,
    required this.sources,
    required this.attribution,
    this.municipalityKey,
    this.state,
    this.country,
    this.range,
    this.name,
    this.category,
    this.distance,
    this.county,
    this.countyKey,
    this.postcodeFromArea = false,
    this.bbox,
    this.properties,
  });

  factory Hit.fromJson(Map<String, dynamic> j) {
    List<String> strings(String key) => [
      for (final s in (j[key] as List<dynamic>? ?? const [])) s as String,
    ];
    final range = j['range'] as Map<String, dynamic>?;
    return Hit(
      label: j['label'] as String,
      street: j['street'] as String? ?? '',
      housenumbers: strings('housenumbers'),
      missing: strings('missing'),
      postcode: j['postcode'] as String?,
      place: j['place'] as String? ?? '',
      district: j['district'] as String?,
      lat: (j['lat'] as num).toDouble(),
      lon: (j['lon'] as num).toDouble(),
      quality: Quality.parse(j['quality'] as String?),
      score: (j['score'] as num? ?? 0).toDouble(),
      sources: strings('sources'),
      attribution: strings('attribution'),
      municipalityKey: j['municipality_key'] as String?,
      state: j['state'] as String?,
      country: j['country'] as String?,
      range: range == null
          ? null
          : HouseRange(
              from: range['from'] as String,
              to: range['to'] as String,
              step: (range['step'] as num? ?? 1).toInt(),
            ),
      name: j['name'] as String?,
      category: j['category'] as String?,
      distance: (j['distance'] as num?)?.toDouble(),
      county: j['county'] as String?,
      countyKey: j['county_key'] as String?,
      postcodeFromArea: j['postcode_from_area'] as bool? ?? false,
      bbox: switch (j['bbox']) {
        [final num w, final num s, final num e, final num n] => Bbox(
          w.toDouble(),
          s.toDouble(),
          e.toDouble(),
          n.toDouble(),
        ),
        _ => null,
      },
      properties: j['properties'] as Map<String, dynamic>?,
    );
  }
}

/// A national park, nature reserve or other protected area; [kind] is `national_park` or `protected_area`, [title]
/// what the law calls it.
class ProtectedArea {
  final String name;
  final String kind;
  final String? title;

  const ProtectedArea({required this.name, required this.kind, this.title});
}

/// The areas a point lies in; null where it lies in no such area.
class Areas {
  final String? postcode;

  /// The locality (*Ortsteil*), and the borough where there is one beside it.
  final String? district;
  final String? borough;
  final String? municipality;
  final String? municipalityKey;

  /// The county (*Landkreis*), or the city that is one.
  final String? county;
  final String? countyKey;
  final String? region;

  /// The state as an ISO 3166-2 code, and its name.
  final String? state;
  final String? stateName;

  /// The country as an ISO 3166-1 code, and its name.
  final String? country;
  final String? countryName;
  final List<ProtectedArea> protected;

  Areas.fromJson(Map<String, dynamic> j)
    : postcode = j['postcode'] as String?,
      district = j['district'] as String?,
      borough = j['borough'] as String?,
      municipality = j['municipality'] as String?,
      municipalityKey = j['municipality_key'] as String?,
      county = j['county'] as String?,
      countyKey = j['county_key'] as String?,
      region = j['region'] as String?,
      state = j['state'] as String?,
      stateName = j['state_name'] as String?,
      country = j['country'] as String?,
      countryName = j['country_name'] as String?,
      protected = [
        for (final p in (j['protected'] as List<dynamic>? ?? const []))
          ProtectedArea(
            name: (p as Map<String, dynamic>)['name'] as String,
            kind: p['kind'] as String,
            title: p['title'] as String?,
          ),
      ];
}

/// The street or road nearest to a point.
class Road {
  final String? name;

  /// Its number: `A 9`, `B 96`.
  final String? number;

  /// OpenStreetMap's `highway`: `motorway`, `residential`, `track` …
  final String roadClass;

  /// Metres from the point, and the nearest point on it.
  final double distance;
  final double lat;
  final double lon;

  /// The kilometre of a motorway, estimated between its markers.
  final double? kilometre;

  Road.fromJson(Map<String, dynamic> j)
    : name = j['name'] as String?,
      number = j['number'] as String?,
      roadClass = j['class'] as String,
      distance = (j['distance'] as num).toDouble(),
      lat = (j['lat'] as num).toDouble(),
      lon = (j['lon'] as num).toDouble(),
      kilometre = (j['kilometre'] as num?)?.toDouble();
}

/// What lies at and around a point.
class Located {
  final double lat;
  final double lon;

  /// Where it lies, in one line; empty without a geo file.
  final String label;

  /// Null without a geo file, or where not asked for.
  final Areas? areas;

  /// Whether it lies in a building; null where the server does not know buildings.
  final bool? inBuilding;

  /// The nearest address – the building's own where [addressOfBuilding].
  final Hit? address;
  final bool addressOfBuilding;
  final Road? road;

  /// The nearest named places, the nearest first.
  final List<Hit> objects;

  /// What the sources' licences ask a client to show with the result.
  final List<String> attribution;

  Located.fromJson(Map<String, dynamic> j)
    : lat = (j['lat'] as num).toDouble(),
      lon = (j['lon'] as num).toDouble(),
      label = j['label'] as String? ?? '',
      areas = j['areas'] == null
          ? null
          : Areas.fromJson(j['areas'] as Map<String, dynamic>),
      inBuilding = j['in_building'] as bool?,
      address = j['address'] == null
          ? null
          : Hit.fromJson(j['address'] as Map<String, dynamic>),
      addressOfBuilding = j['address_of_building'] as bool? ?? false,
      road = j['road'] == null
          ? null
          : Road.fromJson(j['road'] as Map<String, dynamic>),
      objects = [
        for (final o in (j['objects'] as List<dynamic>? ?? const []))
          Hit.fromJson(o as Map<String, dynamic>),
      ],
      attribution = [
        for (final a in (j['attribution'] as List<dynamic>? ?? const []))
          a as String,
      ];
}

/// One question of a batch: a text, or a point.
class BatchItem {
  final Map<String, Object> _json;

  BatchItem.text(String query) : _json = {'q': query};
  BatchItem.point(double lat, double lon) : _json = {'lat': lat, 'lon': lon};
}

/// The answer to one question of a batch: [hits] for a text, [located] for a point, or [error].
class BatchAnswer {
  final List<Hit>? hits;
  final Located? located;
  final String? error;

  BatchAnswer.fromJson(Map<String, dynamic> j)
    : hits = j['hits'] == null
          ? null
          : [
              for (final h in j['hits'] as List<dynamic>)
                Hit.fromJson(h as Map<String, dynamic>),
            ],
      located = j['located'] == null
          ? null
          : Located.fromJson(j['located'] as Map<String, dynamic>),
      error = j['error'] as String?;
}

/// A part of what [Geocoder.locate] says of a point.
enum LocatePart { areas, address, road, objects }

/// A rectangle in degrees (WGS 84).
class Bbox {
  final double west, south, east, north;

  const Bbox(this.west, this.south, this.east, this.north);

  @override
  String toString() => '$west,$south,$east,$north';
}

/// A source of the data a server serves.
class Source {
  /// `osm`, or the official source (`be`, `bb`, …).
  final String id;

  /// The date of its data (`YYYY-MM-DD`), where the index file says it.
  final String? date;

  /// What its licence asks a client to show, where on record.
  final String? attribution;

  /// Its addresses; an address from two sources counts for each.
  final int addresses;

  const Source({
    required this.id,
    this.date,
    this.attribution,
    required this.addresses,
  });
}

/// What the data covers in one state.
class StateCoverage {
  /// The ISO 3166-2 code; null for addresses without a municipality key.
  final String? state;
  final int addresses;

  /// Of them, those with an official coordinate.
  final int official;

  /// Addresses per source.
  final Map<String, int> sources;

  /// Whether the state's official data is loaded (`official`), or OpenStreetMap only (`osm`).
  final String? kind;

  const StateCoverage({
    this.state,
    required this.addresses,
    required this.official,
    required this.sources,
    this.kind,
  });
}

/// What a server serves.
class Data {
  final String version;

  /// The names of the files loaded.
  final List<String> files;
  final int streets;
  final int addresses;

  /// Named places: shops, sights, offices, stations.
  final int names;
  final List<Source> sources;
  final List<StateCoverage> coverage;

  const Data({
    required this.version,
    required this.files,
    required this.streets,
    required this.addresses,
    this.names = 0,
    required this.sources,
    required this.coverage,
  });

  factory Data.fromJson(Map<String, dynamic> j) {
    int count(Object? n) => (n as num? ?? 0).toInt();
    List<Map<String, dynamic>> list(String key) => [
      for (final e in (j[key] as List<dynamic>? ?? const []))
        e as Map<String, dynamic>,
    ];
    return Data(
      version: j['version'] as String? ?? '',
      files: [for (final f in list('files')) f['name'] as String],
      streets: count(j['streets']),
      addresses: count(j['addresses']),
      names: count(j['names']),
      sources: [
        for (final s in list('sources'))
          Source(
            id: s['id'] as String,
            date: s['date'] as String?,
            attribution: s['attribution'] as String?,
            addresses: count(s['addresses']),
          ),
      ],
      coverage: [
        for (final c in list('coverage'))
          StateCoverage(
            state: c['state'] as String?,
            addresses: count(c['addresses']),
            official: count(c['official']),
            kind: c['kind'] as String?,
            sources: {
              for (final e
                  in (c['sources'] as Map<String, dynamic>? ?? const {})
                      .entries)
                e.key: count(e.value),
            },
          ),
      ],
    );
  }
}

/// The server refused or failed: the HTTP status, and the server's message where it sent one.
class GeocoderException implements Exception {
  final int status;
  final String message;

  const GeocoderException(this.status, this.message);

  @override
  String toString() => 'GeocoderException($status): $message';
}

/// A birdokulo geocoder, reached at its base URL: `Geocoder(Uri.parse('https://geo.example.org'))`.
class Geocoder {
  final Uri baseUrl;
  final HttpClient _http;
  final bool _ownsHttp;

  /// [http]: a client of the app's to share (it stays open on [close]); otherwise the geocoder makes its own.
  Geocoder(this.baseUrl, {HttpClient? http})
    : _http = http ?? HttpClient(),
      _ownsHttp = http == null;

  /// Forward geocoding of free text (`Bismarckstraße 27, 50672 Köln`): the best results first. [limit]: 1 to 50,
  /// the server's default otherwise. [complete]: search as you type – the last word may be unfinished. [lat] and
  /// [lon]: among equally good answers the closer comes first. [bbox]: only answers inside.
  Future<List<Hit>> search(
    String query, {
    int? limit,
    bool complete = false,
    double? lat,
    double? lon,
    Bbox? bbox,
  }) => _hits('search', {
    'q': query,
    if (complete) 'complete': 'true',
    ..._options(limit, lat, lon, bbox),
  });

  /// Forward geocoding of an address in fields; a [street] or a [place] is needed, a [postcode] is five digits.
  Future<List<Hit>> searchStructured({
    String? street,
    String? housenumber,
    String? postcode,
    String? place,
    int? limit,
    double? lat,
    double? lon,
    Bbox? bbox,
  }) => _hits('search/structured', {
    if (street != null && street.isNotEmpty) 'street': street,
    if (housenumber != null && housenumber.isNotEmpty)
      'housenumber': housenumber,
    if (postcode != null && postcode.isNotEmpty) 'postcode': postcode,
    if (place != null && place.isNotEmpty) 'place': place,
    ..._options(limit, lat, lon, bbox),
  });

  /// Reverse geocoding: the addresses nearest to a point, the nearest first, each with its [Hit.distance] in metres.
  /// [limit]: 1 to 50 (default 5); [radius]: metres, up to 10,000 (default 1,000).
  Future<List<Hit>> reverse(
    double lat,
    double lon, {
    int? limit,
    double? radius,
  }) => _hits('reverse', {
    'lat': '$lat',
    'lon': '$lon',
    if (limit != null) 'limit': '$limit',
    if (radius != null) 'radius': '$radius',
  });

  /// What lies at and around a point, building or not: postcode, municipality, county, state, country, protected areas,
  /// the nearest address, street and objects. [include]: the parts wanted (default all; [LocatePart.areas] alone is the
  /// quick question). [limit], [radius], [categories] (`tourism`, `natural=peak`): of the objects. Areas and streets need a
  /// server with a geo file. Server 0.4 or newer.
  Future<Located> locate(
    double lat,
    double lon, {
    Set<LocatePart> include = const {},
    int? limit,
    double? radius,
    List<String> categories = const [],
  }) async => Located.fromJson(
    await _get('locate', {
      'lat': '$lat',
      'lon': '$lon',
      if (include.isNotEmpty) 'include': include.map((p) => p.name).join(','),
      if (limit != null) 'limit': '$limit',
      if (radius != null) 'radius': '$radius',
      if (categories.isNotEmpty) 'category': categories.join(','),
    }) as Map<String, dynamic>,
  );

  /// Many questions in one call, at most 10,000; the answers in the order asked. [limit]: results per text (default 1);
  /// [include]: what to say of each point (default areas and address). Server 0.4 or newer.
  Future<List<BatchAnswer>> batch(
    List<BatchItem> items, {
    int? limit,
    Set<LocatePart> include = const {},
  }) async {
    final answers = await _get('batch', const {}, {
      'items': [for (final i in items) i._json],
      if (limit != null) 'limit': limit,
      if (include.isNotEmpty) 'include': include.map((p) => p.name).join(','),
    });
    return [
      for (final a
          in (answers as Map<String, dynamic>)['results'] as List<dynamic>)
        BatchAnswer.fromJson(a as Map<String, dynamic>),
    ];
  }

  /// Whether the server is up: it answers only once its data is loaded.
  Future<bool> health() async {
    try {
      final j = await _get('health', const {});
      return j is Map<String, dynamic> && j['status'] == 'ok';
    } on GeocoderException {
      return false;
    }
  }

  /// What the server serves: version, files, sources with the date of their data, and the addresses per state.
  Future<Data> data() async =>
      Data.fromJson(await _get('data', const {}) as Map<String, dynamic>);

  Map<String, String> _options(
    int? limit,
    double? lat,
    double? lon,
    Bbox? bbox,
  ) => {
    if (limit != null) 'limit': '$limit',
    if (lat != null) 'lat': '$lat',
    if (lon != null) 'lon': '$lon',
    if (bbox != null) 'bbox': '$bbox',
  };

  Future<List<Hit>> _hits(String route, Map<String, String> params) async => [
    for (final j in await _get(route, params) as List<dynamic>)
      Hit.fromJson(j as Map<String, dynamic>),
  ];

  Future<Object?> _get(
    String route,
    Map<String, String> params, [
    Map<String, Object>? body,
  ]) async {
    final path = '${baseUrl.path.replaceAll(RegExp(r'/+$'), '')}/api/v1/$route';
    final uri = baseUrl.replace(
      path: path,
      queryParameters: params.isEmpty ? null : params,
    );
    final request = body == null
        ? await _http.getUrl(uri)
        : await _http.postUrl(uri);
    request.headers.set(HttpHeaders.acceptHeader, 'application/json');
    if (body != null) {
      request.headers.contentType = ContentType.json;
      request.add(utf8.encode(jsonEncode(body)));
    }
    final response = await request.close();
    final text = await response.transform(utf8.decoder).join();
    if (response.statusCode != HttpStatus.ok) {
      var message = 'HTTP ${response.statusCode}';
      try {
        final problem = jsonDecode(text);
        if (problem is Map<String, dynamic> && problem['error'] is String)
          message = problem['error'] as String;
      } on FormatException {
        // No JSON body: keep the status.
      }
      throw GeocoderException(response.statusCode, message);
    }
    return jsonDecode(text);
  }

  /// Closes the geocoder's own HTTP client (not one passed in).
  void close() {
    if (_ownsHttp) _http.close();
  }
}
