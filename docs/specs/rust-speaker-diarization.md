# Rust speaker diarization starts with a pluggable local embedder

**Status:** Assumed

Issue: #172

## Decision

Port the two-channel speaker pipeline in slices. The microphone channel stays
separate: its lines are the user ("You") and carry the stable key `mic`. Only
the system channel is clustered.

The first Rust slice uses a pure-Rust acoustic embedding behind a
`SpeakerEmbedder` trait: voiced-frame pitch statistics, zero-crossing rate and
a high-frequency energy ratio from the stored 16 kHz mono PCM, compared with a
weighted acoustic distance in which pitch dominates. Clusters are renumbered by
first appearance, so keys are stable within a meeting (`system-1`,
`system-2`, ...). Lines shorter than half a second, or with no usable speech,
keep the gap-based fallback label and get no key. The
`org.k2fsa.sherpa.onnx` WeSpeaker model from
[speaker diarization](speaker-diarization.md) replaces the provisional
extractor behind the same trait once it is ported; the thresholds and
limitations recorded there still apply, and no label is presented as a
verified identity.

Speaker memory remains opt-in, as decided in
[local speaker memory](local-speaker-memory.md): a DPAPI-protected local
person store, enrollment only when the user explicitly remembers a named
group, recognition shown as a suggestion that the user applies, and a
Speakers tab that edits stable keys rather than display text. A suggestion
requires a weighted feature distance of at most 0.6 and a 0.15 margin over
the runner-up, the source meeting is excluded from matching, and no audio,
embeddings or feature vectors leave the PC; embeddings stay transient unless
the user enrolls a person.

## Alternatives

- **Ship the gap-based labels only:** rejected; turns are not identities and a
  speaker who returns after a pause keeps changing labels.
- **Wait for an ONNX runtime before any diarization:** rejected for this slice;
  the clustering, stable keys, store and tab do not depend on which embedder
  fills the vectors, and a model-free extractor keeps the whole path
  dependency-free and testable on CI without audio hardware.
- **Persist embeddings inside meeting files:** rejected; it would leave hidden
  copies after the user forgets a person.

## Why

The .NET evaluation showed that embedding quality, not plumbing, dominates
diarization accuracy, so the Rust port should get the plumbing and correction
surface right first, then swap in the model. Keeping the extractor behind a
trait means the later model port changes one implementation, not the
transcript, store or UI code. Synthetic tones exercise clustering and stable
keys deterministically; they do not establish real-world accuracy.
