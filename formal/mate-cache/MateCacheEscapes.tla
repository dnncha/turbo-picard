---- MODULE MateCacheEscapes ----
EXTENDS Naturals

VARIABLES
  nonCanonicalPair,
  distantEvictUnmarked,
  pendingDroppedOnSpill,
  unpairedDropped

vars == <<nonCanonicalPair, distantEvictUnmarked, pendingDroppedOnSpill, unpairedDropped>>

Init ==
  /\ nonCanonicalPair = FALSE
  /\ distantEvictUnmarked = FALSE
  /\ pendingDroppedOnSpill = FALSE
  /\ unpairedDropped = FALSE

EscapeDropWasSpilled ==
  /\ ~nonCanonicalPair
  /\ nonCanonicalPair' = TRUE
  /\ UNCHANGED <<distantEvictUnmarked, pendingDroppedOnSpill, unpairedDropped>>

EscapeDistantEvictUnmarked ==
  /\ ~distantEvictUnmarked
  /\ distantEvictUnmarked' = TRUE
  /\ UNCHANGED <<nonCanonicalPair, pendingDroppedOnSpill, unpairedDropped>>

EscapeDropPendingOnSpilledHit ==
  /\ ~pendingDroppedOnSpill
  /\ pendingDroppedOnSpill' = TRUE
  /\ UNCHANGED <<nonCanonicalPair, distantEvictUnmarked, unpairedDropped>>

EscapeDropUnpairedLeftover ==
  /\ ~unpairedDropped
  /\ unpairedDropped' = TRUE
  /\ UNCHANGED <<nonCanonicalPair, distantEvictUnmarked, pendingDroppedOnSpill>>

Next ==
  \/ EscapeDropWasSpilled
  \/ EscapeDistantEvictUnmarked
  \/ EscapeDropPendingOnSpilledHit
  \/ EscapeDropUnpairedLeftover
  \/ UNCHANGED vars

Spec == Init /\ [][Next]_vars

InvM1 == ~nonCanonicalPair
InvM2 == ~distantEvictUnmarked
InvM3 == ~pendingDroppedOnSpill
InvM4 == ~unpairedDropped

=============================================================================
