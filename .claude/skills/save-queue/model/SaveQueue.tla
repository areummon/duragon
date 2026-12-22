---- MODULE SaveQueue ----
(***************************************************************************)
(* The note save queue, `Saves` in crates/app/src/state/saves.rs, for one   *)
(* note, with the editor that feeds it (crates/app/src/editor/view.rs), the *)
(* two holds that use it (Session::restore_revision and                     *)
(* Session::leave_and_delete in crates/app/src/state/session.rs) and window *)
(* close (boot.rs -> NoteEditor::flush_sync -> Saves::store_all_now).       *)
(*                                                                         *)
(* Each action is one indivisible step in the code: one `Saves` method or   *)
(* one `this.update` closure on the UI thread, or the one background DB     *)
(* write in `Saves::kick`, which runs under the `write_gate` lock.          *)
(*                                                                         *)
(* Words are versions: each edit and each restored draft gets a new, larger *)
(* number, so "newer words" is "a larger number". A deleted note is DELETED,*)
(* larger than any version.                                                *)
(***************************************************************************)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS
    MaxV,       \* how many versions (edits plus restored drafts) the run makes
    MaxFails,   \* how many background writes may fail
    MaxHolds,   \* how many holds may be queued on the note at once
    Mutation    \* "none" for the code as it is; anything else breaks one step on purpose

DELETED == 100
Max(a, b) == IF a >= b THEN a ELSE b

VARIABLES
    ed, edDirty, edOpen,   \* NoteEditor: newest words, `dirty`, editor shows this note
    nv,                    \* last version number handed out
    pending, inFlight,     \* Slot.pending (0 = none), Slot.in_flight
    retry,                 \* Slot.retry is set
    waiters,               \* Slot.flushed: [need, hold]; need = newest words given to Saves at the call
    writes,                \* background writes spawned by kick, not yet run: [v, gen]
    landings,              \* background results not yet handled by `landed`: [v, gen, res]
    gate,                  \* write_gate generation for the note
    hq, hp,                \* holds queued (first runs) and the running hold's phase
    flushRes,              \* what the running hold's `flushed` told it: "none", "true", "false"
    refusing,              \* Slot.refusing
    db,                    \* the note's words in SQLite
    accepted,              \* newest words `put` accepted (or close stored)
    lie,                   \* a `flushed` caller was told "landed" while its words were not in SQLite
    closed, closeNeed,     \* window closed; words store_all_now had to store
    deleted, toForget,     \* the note is deleted; `forget` still to run
    late,                  \* an image being stored or speech being transcribed, whose edit is still to come
    fails

vars == <<ed, edDirty, edOpen, nv, pending, inFlight, retry, waiters, writes, landings, gate,
          hq, hp, flushRes, refusing, db, accepted, lie, closed, closeNeed, deleted, toForget, late, fails>>
edVars == <<ed, edDirty, edOpen, nv>>
kickVars == <<pending, inFlight, retry, waiters, writes, lie, flushRes>>
holdVars == <<hq, hp, refusing>>

Busy == pending # 0 \/ inFlight            \* Slot::busy

\* Slot::tell_flushed: every waiter is told; a running hold learns its own answer.
Tell(ws, ok) ==
    /\ waiters' = {}
    /\ lie' = (lie \/ (ok /\ \E w \in ws : db < w.need))
    /\ flushRes' = IF \E w \in ws : w.hold THEN (IF ok THEN "true" ELSE "false") ELSE flushRes

\* Saves::kick, with `p` the words waiting and `ws` the waiters after this step's other changes.
Kick(p, ws) ==
    /\ retry' = FALSE
    /\ pending' = 0
    /\ IF p = 0
       THEN /\ inFlight' = FALSE /\ writes' = writes
            /\ Tell(ws, TRUE)
       ELSE /\ inFlight' = TRUE
            /\ writes' = writes \cup {[v |-> p, gen |-> gate]}
            /\ waiters' = ws /\ lie' = lie /\ flushRes' = flushRes

\* Saves::put_pending for the editor's words `v` (caller already checked refusing).
PutVals(v) ==
    /\ accepted' = Max(accepted, v)
    /\ IF inFlight
       THEN /\ pending' = v /\ UNCHANGED <<inFlight, retry, waiters, writes, lie, flushRes>>
       ELSE Kick(v, waiters)

RefusesPut == refusing /\ Mutation # "noRefuseCheck"

Init ==
    /\ ed = 1 /\ edDirty = FALSE /\ edOpen = TRUE /\ nv = 1
    /\ pending = 0 /\ inFlight = FALSE /\ retry = FALSE /\ waiters = {}
    /\ writes = {} /\ landings = {} /\ gate = 0
    /\ hq = <<>> /\ hp = "drain" /\ flushRes = "none" /\ refusing = FALSE
    /\ db = 1 /\ accepted = 1 /\ lie = FALSE
    /\ closed = FALSE /\ closeNeed = 0 /\ deleted = FALSE /\ toForget = FALSE /\ late = FALSE /\ fails = 0

(* The writer types: the editor holds newer words, not yet given to Saves. *)
Type ==
    /\ edOpen /\ ~closed /\ nv < MaxV
    /\ nv' = nv + 1 /\ ed' = nv + 1 /\ edDirty' = TRUE
    /\ UNCHANGED <<edOpen, pending, inFlight, retry, waiters, writes, landings, gate, holdVars,
                   flushRes, db, accepted, lie, closed, closeNeed, deleted, toForget, late, fails>>

(* NoteEditor::insert_images stores a file off the UI thread, and voice.rs transcribes speech; the edit comes when
   that is done. Both start from the open window. *)
LateStart ==
    /\ edOpen /\ ~closed /\ ~late
    /\ late' = TRUE
    /\ UNCHANGED <<edVars, kickVars, landings, gate, holdVars, db, accepted, closed, closeNeed, deleted, toForget, fails>>

(* The edit lands (place_image_run, insert_transcript_into_target): it makes the open editor dirty even after window close, since
   flush_sync leaves the note open. With the note left, or a file that is no image, nothing is edited. *)
LateLand ==
    /\ late /\ late' = FALSE
    /\ \/ /\ edOpen /\ nv < MaxV
          /\ nv' = nv + 1 /\ ed' = nv + 1 /\ edDirty' = TRUE
       \/ UNCHANGED <<nv, ed, edDirty>>
    /\ UNCHANGED <<edOpen, kickVars, landings, gate, holdVars, db, accepted, closed, closeNeed, deleted, toForget, fails>>

(* NoteEditor::commit_save (debounce fired, or flush): Saves::put_node. Refused words stay dirty. *)
Commit ==
    /\ edOpen /\ edDirty /\ ~RefusesPut
    /\ edDirty' = FALSE
    /\ PutVals(ed)
    /\ UNCHANGED <<ed, edOpen, nv, landings, gate, holdVars, db, closed, closeNeed, deleted, toForget, late, fails>>

(* NoteEditor::flush after commit: Saves::flushed registers a waiter and kicks when idle. *)
Flushed(isHold) ==
    LET w == [need |-> accepted, hold |-> isHold] IN
    IF inFlight
    THEN /\ waiters' = waiters \cup {w}
         /\ UNCHANGED <<pending, inFlight, retry, writes, lie, flushRes>>
    ELSE Kick(pending, waiters \cup {w})

EditorFlush ==
    /\ edOpen /\ ~edDirty /\ ~closed /\ Busy /\ ~refusing /\ Cardinality(waiters) < 2
    /\ Flushed(FALSE)
    /\ UNCHANGED <<edVars, landings, gate, holdVars, db, accepted, closed, closeNeed, deleted, toForget, late, fails>>

(* The query in Saves::kick on the DB worker, under the write_gate lock: skipped when the generation moved. *)
DbWrite ==
    \E w \in writes :
        /\ writes' = writes \ {w}
        /\ IF (w.gen # gate /\ Mutation # "noGate") \/ (gate # 0 /\ Mutation = "gateStaysShut")
           THEN /\ landings' = landings \cup {[v |-> w.v, gen |-> w.gen, res |-> "skip"]}
                /\ UNCHANGED <<db, fails>>
           ELSE IF deleted     \* save_note_raw: "note not found"
           THEN /\ landings' = landings \cup {[v |-> w.v, gen |-> w.gen, res |-> "err"]}
                /\ UNCHANGED <<db, fails>>
           ELSE \/ /\ db' = w.v
                   /\ landings' = landings \cup {[v |-> w.v, gen |-> w.gen, res |-> "ok"]}
                   /\ UNCHANGED fails
                \/ /\ fails < MaxFails /\ fails' = fails + 1
                   /\ landings' = landings \cup {[v |-> w.v, gen |-> w.gen, res |-> "err"]}
                   /\ UNCHANGED db
    /\ UNCHANGED <<edVars, pending, inFlight, retry, waiters, gate, holdVars, flushRes, accepted, lie,
                   closed, closeNeed, deleted, toForget, late>>

(* A failed write whose generation close has moved past: close stored words at least as new. *)
Overtaken(l) == l.gen # gate /\ Mutation # "noOvertakenCheck"

(* Saves::landed on the UI thread. A slot not in flight (forgotten) ignores the result.
   Ok, skipped, overtaken, or newer words waiting -> kick; else put the failed copy back and retry. *)
Landed ==
    \E l \in landings :
        /\ landings' = landings \ {l}
        /\ IF ~inFlight
           THEN UNCHANGED kickVars
           ELSE IF l.res # "err" \/ Overtaken(l) \/ pending # 0
           THEN Kick(pending, waiters)
           ELSE /\ pending' = IF Mutation = "dropFailedWrite" THEN 0 ELSE l.v
                /\ inFlight' = FALSE /\ retry' = TRUE /\ writes' = writes
                /\ Tell(waiters, Mutation = "flushLiesOnError")
        /\ UNCHANGED <<edVars, gate, holdVars, db, accepted, closed, closeNeed, deleted, toForget, late, fails>>

(* The retry timer set in Saves::landed fires after RETRY_MS. *)
RetryFire ==
    /\ retry
    /\ IF ~inFlight /\ pending # 0
       THEN Kick(pending, waiters)
       ELSE /\ retry' = FALSE /\ UNCHANGED <<pending, inFlight, waiters, writes, lie, flushRes>>
    /\ UNCHANGED <<edVars, landings, gate, holdVars, db, accepted, closed, closeNeed, deleted, toForget, late, fails>>

(* Session::restore_revision / leave_and_delete call Saves::hold. A delete first leaves the note (Leave). *)
StartHold(k) ==
    /\ ~closed /\ Len(hq) < MaxHolds /\ ~deleted /\ "delete" \notin {hq[i] : i \in 1..Len(hq)}
    /\ IF k = "restore" THEN edOpen ELSE ~edOpen
    /\ hq' = Append(hq, k)
    /\ UNCHANGED <<edVars, kickVars, landings, gate, hp, refusing, db, accepted, closed, closeNeed, deleted, toForget, late, fails>>

(* One turn of Saves::drain: store what waits, or start refusing in the same turn. *)
Drain ==
    /\ hq # <<>> /\ hp = "drain"
    /\ IF Busy
       THEN /\ hp' = "waitFlush" /\ Flushed(TRUE) /\ UNCHANGED refusing
       ELSE IF Mutation = "lateRefuse"
       THEN /\ hp' = "refuse" /\ UNCHANGED <<refusing, kickVars>>
       ELSE /\ refusing' = TRUE /\ hp' = "work" /\ UNCHANGED kickVars
    /\ UNCHANGED <<edVars, landings, gate, hq, db, accepted, closed, closeNeed, deleted, toForget, late, fails>>

LateRefuse ==   \* only reachable under Mutation = "lateRefuse"
    /\ hp = "refuse" /\ refusing' = TRUE /\ hp' = "work"
    /\ UNCHANGED <<edVars, kickVars, landings, gate, hq, db, accepted, closed, closeNeed, deleted, toForget, late, fails>>

(* drain awaits its `flushed`: landed -> drain again; failed -> the hold fails without its work. *)
FlushAnswered ==
    /\ hp = "waitFlush" /\ flushRes # "none"
    /\ flushRes' = "none"
    /\ hp' = IF flushRes = "true" THEN "drain" ELSE "release"
    /\ UNCHANGED <<edVars, pending, inFlight, retry, waiters, writes, lie, landings, gate, hq, refusing,
                   db, accepted, closed, closeNeed, deleted, toForget, late, fails>>

(* The hold's work: Db::restore_revision, or Trash::delete. Either may fail. *)
Work ==
    /\ hp = "work"
    /\ \/ /\ Head(hq) = "restore" /\ nv < MaxV
          /\ nv' = nv + 1 /\ db' = nv + 1 /\ hp' = "show"
          /\ UNCHANGED deleted
       \/ /\ Head(hq) = "delete"
          /\ db' = DELETED /\ deleted' = TRUE /\ hp' = "release"
          /\ UNCHANGED nv
       \/ /\ hp' = "release" /\ UNCHANGED <<nv, db, deleted>>
    /\ UNCHANGED <<ed, edDirty, edOpen, kickVars, landings, gate, hq, refusing, accepted, closed, closeNeed, toForget, late, fails>>

(* restore_revision's `s.show(note)`: the old editor retires (its commit is refused), the restored draft shows. *)
Show ==
    /\ hp = "show" /\ hp' = "release"
    /\ IF edOpen /\ edDirty /\ ~RefusesPut THEN PutVals(ed) ELSE UNCHANGED <<accepted, kickVars>>
    /\ IF edOpen THEN ed' = db ELSE UNCHANGED ed
    /\ edDirty' = FALSE
    /\ UNCHANGED <<edOpen, nv, landings, gate, hq, refusing, db, closed, closeNeed, deleted, toForget, late, fails>>

(* Saves::release: stop refusing, give the next hold its turn. leave_and_delete then forgets a deleted note. *)
Release ==
    /\ hp = "release"
    /\ refusing' = FALSE /\ hq' = Tail(hq) /\ hp' = "drain"
    /\ toForget' = (toForget \/ (Head(hq) = "delete" /\ deleted))
    /\ UNCHANGED <<edVars, kickVars, landings, gate, db, accepted, closed, closeNeed, deleted, late, fails>>

(* Saves::forget, after the delete's hold released. *)
Forget ==
    /\ toForget /\ toForget' = FALSE
    /\ pending' = 0 /\ retry' = FALSE /\ inFlight' = FALSE /\ writes' = writes
    /\ Tell(waiters, FALSE)
    /\ UNCHANGED <<edVars, landings, gate, holdVars, db, accepted, closed, closeNeed, deleted, late, fails>>

(* Session::leave -> NoteEditor::retire: commit, then stop saving this note. *)
Leave ==
    /\ edOpen /\ ~closed
    /\ IF edDirty /\ ~RefusesPut THEN PutVals(ed) ELSE UNCHANGED <<accepted, kickVars>>
    /\ edOpen' = FALSE /\ edDirty' = FALSE
    /\ UNCHANGED <<ed, nv, landings, gate, holdVars, db, closed, closeNeed, deleted, toForget, late, fails>>

(* Session::open: wait_hold, flushed, then load the note from SQLite. *)
Reopen ==
    /\ ~edOpen /\ ~deleted /\ ~closed /\ hq = <<>> /\ ~Busy
    /\ edOpen' = TRUE /\ ed' = db /\ edDirty' = FALSE
    /\ UNCHANGED <<nv, kickVars, landings, gate, holdVars, db, accepted, closed, closeNeed, deleted, toForget, late, fails>>

(* Window close: NoteEditor::flush_sync -> Saves::store_all_now_node, written straight to SQLite. *)
Close ==
    /\ ~closed
    /\ closed' = TRUE /\ edDirty' = FALSE
    /\ IF refusing
       THEN /\ closeNeed' = 0
            /\ UNCHANGED <<pending, retry, gate, db, accepted>>
       ELSE LET last == IF edOpen /\ edDirty THEN ed ELSE 0
                p == IF last # 0 THEN last ELSE pending
            IN /\ retry' = FALSE /\ pending' = 0
               /\ accepted' = Max(accepted, p)
               /\ IF p # 0
                  THEN /\ gate' = gate + 1
                       /\ db' = IF deleted THEN db ELSE p
                       /\ closeNeed' = IF deleted THEN 0 ELSE p
                  ELSE /\ closeNeed' = 0 /\ UNCHANGED <<gate, db>>
    /\ UNCHANGED <<ed, edOpen, nv, inFlight, waiters, writes, lie, flushRes, landings, holdVars, deleted, toForget, late, fails>>

Next ==
    \/ Type \/ LateStart \/ LateLand \/ Commit \/ EditorFlush \/ DbWrite \/ Landed \/ RetryFire
    \/ StartHold("restore") \/ StartHold("delete") \/ Drain \/ LateRefuse \/ FlushAnswered
    \/ Work \/ Show \/ Release \/ Forget \/ Leave \/ Reopen \/ Close

Spec == Init /\ [][Next]_vars

----------------------------------------------------------------------------
TypeOK ==
    /\ ed \in 0..MaxV /\ nv \in 1..MaxV /\ pending \in 0..MaxV /\ accepted \in 0..MaxV
    /\ db \in (0..MaxV) \cup {DELETED}
    /\ hp \in {"drain", "waitFlush", "refuse", "work", "show", "release"}
    /\ late \in BOOLEAN /\ flushRes \in {"none", "true", "false"} /\ Len(hq) \in 0..MaxHolds

(* Newer words are never overwritten by older ones, and a deleted note stays deleted. *)
NeverOlderWords == [][db' >= db]_db

(* When a hold starts its work, every word Saves accepted is already in SQLite. *)
HoldSeesEveryWord == hp = "work" => db >= accepted

(* While a hold has the note, no save of it is waiting or on its way. *)
NothingWritesDuringHold == refusing => (pending = 0 /\ ~inFlight /\ writes = {})

(* `flushed` reports "landed" only when the words it waited for are in SQLite. *)
FlushTellsTruth == ~lie

(* Window close stores the words that were waiting or still in the editor. *)
CloseStoresWords == closed => db >= closeNeed

(* Once nothing is waiting, retrying, writing or holding, SQLite has every accepted word. *)
AtRestEverythingStored ==
    (pending = 0 /\ ~inFlight /\ ~retry /\ writes = {} /\ landings = {} /\ hq = <<>>) => db >= accepted
====
