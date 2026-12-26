# 0459. Let typed characters give up their slot in the window queue

- Status: Proposed
- Source: [Core #1619](https://github.com/xila-project/core/issues/1619)
- Date: 2026-12-26
- Crates: xila-graphics
- Review trigger: An application reads more typed characters from `Key` events than the queue holds, or named keys also fill the queue.

## Context

Each window has a queue of 16 regular events. A character that a widget receives adds one `Key` event. `Key` events were never evicted. LVGL reads all the queued characters of an input device in one pass, and the consumer reads its events later. A test typed a line of 36 characters and then pressed `Enter`: the queue held 16 `Key` events, and `Pressed`, `Released`, `Clicked`, `Ready` and `ValueChanged` were lost. A barcode reader and an injected text send keys in this way.

## Decision

The `Key` event of a character (`Key::Character`) has its own tier, between the transient events and the state events. A more important event evicts the oldest one when the queue is full. A character does not evict a character. Named keys, such as `Enter` and the arrows, stay lifecycle events. A character does not stop the merge of two state events of its widget. Each eviction is counted and logged.

## Alternatives that were rejected

- Let the injection send a few characters in each pass. It does not help a real input device. The number of characters for each pass depends on the time between two reads of the consumer, so no number is safe. To wait for room in the queue, the injection must know the window that has the focus, and it must have a limit for a consumer that never reads.
- No `Key` event for a text area, with a choice for each widget. An application that wants the events must then ask for them, and the queue of another widget still fills.
- A larger queue. Each window then uses more RAM, and a longer text still fills it.

## Impact on the design priorities

- RAM: no change. The tier comes from the key that the event already holds.
- Flash memory: a few instructions. Not measured.
- Processor time: one more step in the search of a victim in a full queue.
- Security and stability: a burst of characters can no longer remove the press that follows it.

## Consequences

- A consumer that reads characters from `Key` events can lose characters, as before. It now loses the oldest ones when more important events arrive. The text widget keeps the complete text.
- A burst of named keys, such as `Backspace`, can still fill the queue and reject the next press.
- `inject_text` and `inject_text_chunk` do not change.
