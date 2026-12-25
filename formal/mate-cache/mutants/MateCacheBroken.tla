---- MODULE MateCacheBroken ----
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
  finished

vars == <<next, input, pending, pendingBytes, spilled, may, spillSeq, completed, finished>>

PendingKeys == {k \in Keys : pending[k] # None}
PendingCount == Cardinality(PendingKeys)

OrdsOf(k) == SelectSeq([i \in 1..next |-> i], LAMBDA o: input[o].key = k)
SeqSet(seq) == {seq[i] : i \in 1..Len(seq)}

RECURSIVE PairUp(_, _)
PairUp(ords, i) ==
  IF i + 1 <= Len(ords)
  THEN {{ords[i], ords[i + 1]}} \union PairUp(ords, i + 2)
  ELSE {}

CanonicalPairs == UNION {PairUp(OrdsOf(k), 1) : k \in Keys}
ExactPairsOf(seq) ==
  UNION {PairUp(SelectSeq([i \in 1..next |-> i],
                          LAMBDA o: o \in SeqSet(seq) /\ input[o].key = k), 1)
         : k \in Keys}

TypeOK ==
  /\ next \in 0..MaxRecords
  /\ Len(input) = next
  /\ \A i \in 1..next : input[i].key \in Keys /\ input[i].size \in {1, 2, 4}
  /\ pending \in [Keys -> 0..MaxRecords]
  /\ pendingBytes \in Nat
  /\ spilled \subseteq Keys
  /\ may \subseteq Keys
  /\ finished \in BOOLEAN

SpilledMay == spilled \subseteq may
PairsCanonical == completed \subseteq CanonicalPairs
FinishedComplete == finished => completed = CanonicalPairs

Init ==
  /\ next = 0
  /\ input = <<>>
  /\ pending = [k \in Keys |-> None]
  /\ pendingBytes = 0
  /\ spilled = {}
  /\ may = {}
  /\ spillSeq = <<>>
  /\ completed = {}
  /\ finished = FALSE

Arrive(k, s, o) ==
  /\ next' = o
  /\ input' = Append(input, [key |-> k, size |-> s])
  /\ finished' = finished

Input(k, s) ==
  /\ ~finished
  /\ next < MaxRecords
  /\ k \in Keys
  /\ s \in {1, 2, 4}
  /\ LET o == next + 1 IN
     \/ /\ pending[k] # None
        /\ completed' = completed \union {{pending[k], o}}
        /\ pending' = [pending EXCEPT ![k] = None]
        /\ pendingBytes' = pendingBytes - input[pending[k]].size
        /\ spillSeq' = spillSeq
        /\ spilled' = spilled
        /\ may' = may
        /\ Arrive(k, s, o)
     \/ /\ pending[k] = None
        /\ s > MaxBytes
        /\ spilled' = spilled \union {k}
        /\ may' = may \union {k}
        /\ spillSeq' = Append(spillSeq, o)
        /\ pending' = pending
        /\ pendingBytes' = pendingBytes
        /\ completed' = completed
        /\ Arrive(k, s, o)
     \/ /\ pending[k] = None
        /\ s <= MaxBytes
        /\ PendingCount = MaxPending \/ pendingBytes + s > MaxBytes
        /\ LET flushSeq == SelectSeq([i \in 1..next |-> i],
                                     LAMBDA x: \E kk \in PendingKeys: pending[kk] = x)
               newSpill == spillSeq \o flushSeq
           IN
           /\ spilled' = spilled \union PendingKeys
           /\ may' = may \union PendingKeys
           /\ spillSeq' = newSpill
           /\ pending' = [x \in Keys |-> IF x = k THEN o ELSE None]
           /\ pendingBytes' = s
           /\ completed' = completed
           /\ Arrive(k, s, o)
     \/ /\ pending[k] = None
        /\ s <= MaxBytes
        /\ ~(PendingCount = MaxPending \/ pendingBytes + s > MaxBytes)
        /\ pending' = [pending EXCEPT ![k] = o]
        /\ pendingBytes' = pendingBytes + s
        /\ spillSeq' = spillSeq
        /\ spilled' = spilled
        /\ may' = may
        /\ completed' = completed
        /\ Arrive(k, s, o)

Finish ==
  /\ ~finished
  /\ LET flushSeq == SelectSeq([i \in 1..next |-> i],
                               LAMBDA x: \E kk \in PendingKeys: pending[kk] = x)
         newSpill == spillSeq \o flushSeq
     IN
     /\ spilled' = spilled \union PendingKeys
     /\ may' = may \union PendingKeys
     /\ spillSeq' = newSpill
     /\ pending' = [k \in Keys |-> None]
     /\ pendingBytes' = 0
     /\ completed' = completed \union ExactPairsOf(newSpill)
     /\ finished' = TRUE
     /\ UNCHANGED <<next, input>>

DoneStutter ==
  /\ finished
  /\ UNCHANGED vars

Next ==
  \/ \E k \in Keys, s \in {1, 2, 4}: Input(k, s)
  \/ Finish
  \/ DoneStutter

Spec == Init /\ [][Next]_vars
=============================================================================
