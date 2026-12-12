// SPDX-License-Identifier: MIT
// The client of the birdokulo geocoder's API (`birdokulo serve`, /api/v1), as api/openapi.json describes it – with
// dart:io's HttpClient, no packages.

import 'dart:convert';
import 'dart:io';

/// How good a result is (the API's `QualityView`); [unknown] for a value a newer server may send.
enum Quality {
  exact,
  block,
  partialBlock,
  interpolated,
  street,
  place,
  unknown;

  static Quality parse(String? value) => switch (value) {
        'exact' => exact,
        'block' => block,
        'partial_block' => partialBlock,
        'interpolated' => interpolated,
        'street' => street,
        'place' => place,
        _ => unknown,
      };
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
  });

  factory Hit.fromJson(Map<String, dynamic> j) {
    List<String> strings(String key) => [for (final s in (j[key] as List<dynamic>? ?? const [])) s as String];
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
  /// the server's default otherwise.
  Future<List<Hit>> search(String query, {int? limit}) async {
    final path = '${baseUrl.path.replaceAll(RegExp(r'/+$'), '')}/api/v1/search';
    final uri = baseUrl.replace(
      path: path,
      queryParameters: {'q': query, if (limit != null) 'limit': '$limit'},
    );
    final request = await _http.getUrl(uri);
    request.headers.set(HttpHeaders.acceptHeader, 'application/json');
    final response = await request.close();
    final body = await response.transform(utf8.decoder).join();
    if (response.statusCode != HttpStatus.ok) {
      var message = 'HTTP ${response.statusCode}';
      try {
        final problem = jsonDecode(body);
        if (problem is Map<String, dynamic> && problem['error'] is String) message = problem['error'] as String;
      } on FormatException {
        // No JSON body: keep the status.
      }
      throw GeocoderException(response.statusCode, message);
    }
    return [for (final j in jsonDecode(body) as List<dynamic>) Hit.fromJson(j as Map<String, dynamic>)];
  }

  /// Closes the geocoder's own HTTP client (not one passed in).
  void close() {
    if (_ownsHttp) _http.close();
  }
}
