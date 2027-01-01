'use strict';
// Where a track is, for a widget that counts on by itself between the media bridge's state lines.
// Nothing here keeps state or reads a clock.

// How far a line's position may be from what the widget counts before the widget is corrected (seconds).
const DRIFT_S = 1.5;

// What a state line says about the timeline: the position and when the player set it (Unix ms).
//   -> { position, updatedAt }, or null when the line doesn't say when
function timelineOf(line) {
  if (!line || !line.active) return null;
  if (!Number.isFinite(line.position) || !Number.isFinite(line.updatedAt)) return null;
  return { position: line.position, updatedAt: line.updatedAt };
}

// Whether a state line puts the track somewhere else than the widget is counting (a seek, say).
//   line:     the state line
//   last:     timelineOf() of the line before it, or null
//   expected: where the widget is by its own counting, in seconds
// The position on a line is where the track was when the player last set its timeline. A line that only came
// because something else changed (shuffle, repeat) carries the same timeline as the line before: it is as old
// as that one and says nothing new, however far the widget has counted on since.
function moved(line, last, expected) {
  const t = timelineOf(line);
  if (t && last && t.position === last.position && t.updatedAt === last.updatedAt) return false;
  return Math.abs(line.position - expected) > DRIFT_S;
}

module.exports = { DRIFT_S, timelineOf, moved };
