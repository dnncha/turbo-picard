---- MODULE MateCache ----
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

RECURSIVE SumBytes(_)
SumBytes(ks) ==
  IF ks = {} THEN 0
  ELSE LET k == CHOOSE x \in ks : TRUE
       IN input[pending[k]].size + SumBytes(ks \ {k})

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

ExactUnpairedOf(seq) ==
  UNION {UnpairedOf(SelectSeq([i \in 1..next |-> i],
                              LAMBDA o: o \in SeqSet(seq) /\ input[o].key = k))
         : k \in Keys}

TypeOK ==
  /\ next \in 0..MaxRecords
  /\ Len(input) = next
  /\ \A i \in 1..next : input[i].key \in Keys /\ input[i].size \in {1, 2, 4}
  /\ pending \in [Keys -> 0..MaxRecords]
  /\ pendingBytes \in Nat
  /\ pendingBytes = SumBytes(PendingKeys)
  /\ spilled \subseteq Keys
  /\ may \subseteq Keys
  /\ finished \in BOOLEAN

SpilledMay == spilled \subseteq may
PairsCanonical == completed \subseteq CanonicalPairs
FinishedComplete == finished => completed = CanonicalPairs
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

Arrive(k, s, o) ==
  /\ next' = o
  /\ input' = Append(input, [key |-> k, size |-> s])
  /\ unpaired' = unpaired
  /\ finished' = finished

Input(k, s) ==
  /\ ~finished
  /\ next < MaxRecords
  /\ k \in Keys
  /\ s \in {1, 2, 4}
  /\ LET o == next + 1 IN
     \/ /\ k \in may
        /\ spilled' = spilled \union {k}
        /\ may' = may
        /\ spillSeq' =
             IF pending[k] # None THEN Append(Append(spillSeq, pending[k]), o)
             ELSE Append(spillSeq, o)
        /\ pending' = [pending EXCEPT ![k] = None]
        /\ pendingBytes' =
             pendingBytes - (IF pending[k] # None THEN input[pending[k]].size ELSE 0)
        /\ completed' = completed
        /\ Arrive(k, s, o)
     \/ /\ k \notin may
        /\ pending[k] # None
        /\ completed' = completed \union {{pending[k], o}}
        /\ pending' = [pending EXCEPT ![k] = None]
        /\ pendingBytes' = pendingBytes - input[pending[k]].size
        /\ spillSeq' = spillSeq
        /\ spilled' = spilled
        /\ may' = may
        /\ Arrive(k, s, o)
     \/ /\ k \notin may
        /\ pending[k] = None
        /\ s > MaxBytes
        /\ spilled' = spilled \union {k}
        /\ may' = may \union {k}
        /\ spillSeq' = Append(spillSeq, o)
        /\ pending' = pending
        /\ pendingBytes' = pendingBytes
        /\ completed' = completed
        /\ Arrive(k, s, o)
     \/ /\ k \notin may
        /\ pending[k] = None
        /\ s <= MaxBytes
        /\ PendingCount = MaxPending \/ pendingBytes + s > MaxBytes
        /\ \E distant \in SUBSET PendingKeys :
           \E fpAfter \in BOOLEAN :
           LET kept == PendingKeys \ distant
               keptBytes == SumBytes(kept)
               evicted == Cardinality(distant)
               fallbackFlush == (4 * evicted < PendingCount) \/ (4 * keptBytes >= 3 * MaxBytes)
               evictSet == IF fallbackFlush THEN PendingKeys ELSE distant
               evictSeq == SelectSeq([i \in 1..next |-> i],
                                     LAMBDA x: \E kk \in evictSet: pending[kk] = x)
               remPending == [x \in Keys |-> IF x \in evictSet THEN None ELSE pending[x]]
               remBytes == IF fallbackFlush THEN 0 ELSE keptBytes
               afterSpill == spillSeq \o evictSeq
           IN
           IF fpAfter THEN
             /\ spilled' = spilled \union evictSet \union {k}
             /\ may' = may \union evictSet \union {k}
             /\ spillSeq' = Append(afterSpill, o)
             /\ pending' = remPending
             /\ pendingBytes' = remBytes
             /\ completed' = completed
             /\ Arrive(k, s, o)
           ELSE
             /\ spilled' = spilled \union evictSet
             /\ may' = may \union evictSet
             /\ spillSeq' = afterSpill
             /\ pending' = [remPending EXCEPT ![k] = o]
             /\ pendingBytes' = remBytes + s
             /\ completed' = completed
             /\ Arrive(k, s, o)
     \/ /\ k \notin may
        /\ pending[k] = None
        /\ s <= MaxBytes
        /\ ~(PendingCount = MaxPending \/ pendingBytes + s > MaxBytes)
        /\ pending' = [pending EXCEPT ![k] = o]
        /\ pendingBytes' = pendingBytes + s
        /\ spillSeq' = spillSeq
        /\ spilled' = spilled
        /\ may' = may
        /\ completed' = completed
        /\ Arrive(k, s, o)

FalsePositive(k) ==
  /\ ~finished
  /\ k \in Keys
  /\ k \notin may
  /\ may' = may \union {k}
  /\ UNCHANGED <<next, input, pending, pendingBytes, spilled, spillSeq, completed, unpaired, finished>>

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
     /\ unpaired' = ExactUnpairedOf(newSpill)
     /\ finished' = TRUE
     /\ UNCHANGED <<next, input>>

DoneStutter ==
  /\ finished
  /\ UNCHANGED vars

Next ==
  \/ \E k \in Keys, s \in {1, 2, 4}: Input(k, s)
  \/ \E k \in Keys: FalsePositive(k)
  \/ Finish
  \/ DoneStutter

Spec == Init /\ [][Next]_vars
=============================================================================
