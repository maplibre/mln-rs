/// The binding's handwritten runtime, which the generated surface calls:
/// the calls' diagnostic and argument memory, the native handles that tie
/// objects to Dart's garbage collector, and the delivery queue that brings
/// the library's completions and callbacks to the calling isolate.
///
/// `public.dart` holds what the package exports; the rest is the generated
/// code's.
library;

import 'dart:async';
import 'dart:collection';
import 'dart:convert';
import 'dart:ffi';
import 'dart:isolate';
import 'dart:typed_data';

import 'package:ffi/ffi.dart';

import '../generated/ffi.dart' show apiEpoch, exceptionOf;
import '../generated/status.dart';
import 'c.dart';

part 'calls.dart';
part 'delivery.dart';
part 'objects.dart';
part 'public.dart';
