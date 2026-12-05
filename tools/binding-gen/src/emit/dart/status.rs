//! `status.dart`: an exception class for each failing status of the C API
//! (`c::Status`), the error kinds as a value, and the conversions between
//! statuses and both. It depends on no surface.

use std::fmt::Write as _;

use mln_ffi_model::c::Status;
use mln_ffi_model::schema::ErrorKind;

use super::names;
use crate::emit::text::reflow;

/// The exception class of a failing status: `InvalidArgumentException`.
pub(crate) fn exception(status: Status) -> String {
    format!("{}Exception", status.name())
}

/// The value of `ErrorKind` that names a failing `status`: `wrongThread`.
fn status_value(status: Status) -> String {
    names::member(&mln_ffi_model::naming::snake(status.name()))
}

fn doc(out: &mut String, text: &str, indent: usize) {
    let pad = " ".repeat(indent);
    for (index, paragraph) in reflow(text, 80 - indent - 4).into_iter().enumerate() {
        if index > 0 {
            let _ = writeln!(out, "{pad}///");
        }
        for line in paragraph {
            let _ = writeln!(out, "{pad}/// {line}");
        }
    }
}

/// The text of `status.dart`.
pub(crate) fn file() -> String {
    let mut out = String::from(HEADER);
    let failing = || Status::ALL.into_iter().filter(|status| *status != Status::Ok);
    out.push_str(
        "\n/// The failure of a call of the library, or of the work that it \
         started.\n///\n/// Each failing status of the C API is a subclass.\nsealed class MapLibreException \
         implements Exception {\n  const MapLibreException(this.message);\n\n  /// What failed, as the library \
         says.\n  final String message;\n\n  /// The failure's kind.\n  ErrorKind get kind;\n\n  @override\n  String toString() => '$runtimeType: \
         $message';\n}\n",
    );
    for status in failing() {
        let name = exception(status);
        out.push('\n');
        let mut text = status.summary().to_owned();
        if status == Status::Error(ErrorKind::Failed) {
            text.push_str(" A status that this binding doesn't know is this exception too.");
        }
        doc(&mut out, &text, 0);
        // A stream's overflow is a failure of its own.
        let modifier = if status == Status::Error(ErrorKind::Failed) { "base" } else { "final" };
        let _ = writeln!(
            out,
            "{modifier} class {name} extends MapLibreException {{\n  /// An exception with `message`.\n  const \
             {name}(super.message);\n\n  @override\n  ErrorKind get kind => ErrorKind.{};\n}}",
            status_value(status)
        );
    }
    out.push_str(
        "\n/// A stream that can't drop items held as many as it can, because its\n/// consumer fell behind, which \
         ended it.\nfinal class StreamOverflowException extends FailedException {\n  /// An exception with \
         `message`.\n  const StreamOverflowException(super.message);\n\n  @override\n  ErrorKind get kind => \
         ErrorKind.streamOverflow;\n}\n",
    );
    out.push_str(
        "\n/// The kind of a failure, as a value: one for each failing status of the C\n/// API, and \
         [streamOverflow].\nenum ErrorKind {\n",
    );
    for status in failing() {
        doc(&mut out, status.summary(), 2);
        let _ = writeln!(out, "  {},\n", status_value(status));
    }
    doc(
        &mut out,
        "A stream that can't drop items held as many as it can, because its consumer fell behind, which ended \
         the stream. Its [StreamOverflowException] is a [FailedException].",
        2,
    );
    out.push_str("  streamOverflow,\n}\n");
    out
}

/// The conversions between statuses and exceptions, which `ffi.dart`
/// declares for the binding's own use.
pub(crate) fn conversions() -> String {
    let mut out = String::new();
    let failing = || Status::ALL.into_iter().filter(|status| *status != Status::Ok);
    out.push_str(
        "\n/// The exception of a failing `status`, with `message`. A status that\n/// this binding doesn't know is \
         a [FailedException].\nMapLibreException exceptionOf(int status, String message) => switch (status) {\n",
    );
    for status in failing() {
        let _ = writeln!(out, "  {} => {}(message),", status.value(), exception(status));
    }
    out.push_str("  _ => FailedException(message),\n};\n");
    out.push_str(
        "\n/// The kind of a failing `status`, or null for `MLN_STATUS_OK`. A status\n/// that this binding doesn't \
         know is [ErrorKind.failed].\nErrorKind? errorKindOf(int status) => switch (status) {\n  0 => null,\n",
    );
    for status in failing() {
        let _ = writeln!(out, "  {} => ErrorKind.{},", status.value(), status_value(status));
    }
    out.push_str("  _ => ErrorKind.failed,\n};\n");
    out.push_str(
        "\n/// The status of `kind`, or `MLN_STATUS_OK` for null. A stream's overflow\n/// is a failure.\nint \
         statusOf(ErrorKind? kind) => switch (kind) {\n  null => 0,\n",
    );
    for status in failing() {
        let _ = writeln!(out, "  ErrorKind.{} => {},", status_value(status), status.value());
    }
    let _ = writeln!(out, "  ErrorKind.streamOverflow => {},", Status::Error(ErrorKind::Failed).value());
    out.push_str("};\n");
    out
}

const HEADER: &str = "// Generated by `binding-gen emit dart`. Do not edit.
//
// The exceptions of the Dart binding of mln-rs's C API: one for each failing
// status of the C API.

/// The exceptions of the library's calls.
library;
";
