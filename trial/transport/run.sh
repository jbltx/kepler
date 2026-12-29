#!/bin/sh
B=${B:-bench/target/release/bench}
for m in udp wt-dgram rtc-unrel wt-uni rtc-unord wt-stream rtc-rel tcp; do
  $B $m 0 20 600 1 2>/dev/null
  for s in 1 2 3; do $B $m 0.02 20 1800 $s 2>/dev/null; done
done
