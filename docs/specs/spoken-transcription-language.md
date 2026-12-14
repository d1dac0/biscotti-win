# Spoken transcription language (#197)

Status: Implemented

## Decision

Keep Auto as the default and offer English and Spanish in Windows Settings.
This setting changes only Whisper speech recognition; it does not translate
the transcript or dictate the summary language. Save a snapshot on each new
recording or audio import, including an explicit Auto. Live and final
transcription share the same option construction, so changing Settings while
a meeting is recording cannot switch its language on the final pass.

## Alternatives and compatibility

A setting read separately on every transcription pass would be simpler, but
could silently make the final transcript disagree with the live one. A
per-meeting editor is outside this change. Old settings default to Auto.
Old meeting records without a language snapshot use the current setting if
transcribed. The snapshot lives in the existing protected meeting record.

## Validation

Check setting and meeting serialization, the shared Whisper option mapping,
and the UI build. Native Windows smoke check: choose Español and record a
short synthetic Spanish conversation. Change Settings to English before
ending; live and final should remain Spanish. Import Spanish test audio
while Español is selected and confirm the override persists through
transcription. Restore Auto and verify detection still works.
