#!/bin/bash
# Queues round 3 directly on quiet.sh (its lock serializes), instead of waiting for an empty queue.
D=/root/arena/ha1206
echo "$(date +%T) queue round 3 (direct)" >> $D/drive.status
/root/akio-bench/quiet.sh run $D/round.sh 3 >> $D/round3.out 2>&1
echo "$(date +%T) round 3 rc=$?" >> $D/drive.status
echo DRIVEDONE >> $D/drive.status
