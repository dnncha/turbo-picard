---- MODULE MateCacheDropUnpaired ----
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS Keys, MaxPending, MaxBytes, MaxRecords

None == 0

VARIABLES
  next,
  input,
  pending,
  pendingBytes,
  spilled,
  may,
  spillSeq,
  completed,
  unpaired,
  finished

vars == <<next, input, pending, pendingBytes, spilled, may, spillSeq, completed, unpaired, finished>>

PendingKeys == {k \in Keys : pending[k] # None}
PendingCount == Cardinality(PendingKeys)

OrdsOf(k) == SelectSeq([i \in 1..next |-> i], LAMBDA o: input[o].key = k)
SeqSet(seq) == {seq[i] : i \in 1..Len(seq)}

RECURSIVE PairUp(_, _)
PairUp(ords, i) ==
  IF i + 1 <= Len(ords)
  THEN {{ords[i], ords[i + 1]}} \union PairUp(ords, i + 2)
  ELSE {}

UnpairedOf(ords) ==
  IF Len(ords) % 2 = 1 THEN {ords[Len(ords)]} ELSE {}

CanonicalPairs == UNION {PairUp(OrdsOf(k), 1) : k \in Keys}
CanonicalUnpaired == UNION {UnpairedOf(OrdsOf(k)) : k \in Keys}

ExactPairsOf(seq) ==
  UNION {PairUp(SelectSeq([i \in 1..next |-> i],
                          LAMBDA o: o \in SeqSet(seq) /\ input[o].key = k), 1)
         : k \in Keys}

PairsCanonical == completed \subseteq CanonicalPairs
FinishedUnpairedComplete == finished => unpaired = CanonicalUnpaired

Init ==
  /\ next = 0
  /\ input = <<>>
  /\ pending = [k \in Keys |-> None]
  /\ pendingBytes = 0
  /\ spilled = {}
  /\ may = {}
  /\ spillSeq = <<>>
  /\ completed = {}
  /\ unpaired = {}
  /\ finished = FALSE

Input(k, s) ==
  /\ ~finished
  /\ next < MaxRecords
  /\ k \in Keys
  /\ s \in {1, 2, 4}
  /\ LET o == next + 1 IN
     /\ next' = o
     /\ input' = Append(input, [key |-> k, size |-> s])
     /\ pending' = pending
     /\ pendingBytes' = pendingBytes
     /\ spilled' = spilled \union {k}
     /\ may' = may \union {k}
     /\ spillSeq' = Append(spillSeq, o)
     /\ completed' = completed
     /\ unpaired' = unpaired
     /\ finished' = finished

Finish ==
  /\ ~finished
  /\ completed' = completed \union ExactPairsOf(spillSeq)
  /\ unpaired' = {}
  /\ finished' = TRUE
  /\ UNCHANGED <<next, input, pending, pendingBytes, spilled, may, spillSeq>>

DoneStutter ==
  /\ finished
  /\ UNCHANGED vars

Next ==
  \/ \E k \in Keys, s \in {1, 2, 4}: Input(k, s)
  \/ Finish
  \/ DoneStutter

Spec == Init /\ [][Next]_vars
=============================================================================
