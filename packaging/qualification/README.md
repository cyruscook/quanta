# Reference CPU qualification

The baseline was measured before the 1.0 renderer changes with the 0.0.1 release-profile CLI on Linux x86-64, an AMD EPYC 9V45, four allocated CPU cores and 16 GiB RAM. Each request launches a fresh CLI process. The full-size 14-bit CR2 is the verified 25 MB Canon EOS 7D corpus member. The long recipe applies 32 masked adjustments to the 256 × 320 reference DNG.

`scripts/benchmark --binary target/release/quanta --raw-cache "$QUANTA_RAW_CACHE" --budgets packaging/qualification/budgets.json` reports end-to-end wall time, peak resident memory from Linux wait4, and the maximum observed increase in bytes under the temporary document and destination (sampled at 10 ms). The clock includes process startup. Filesystem caches are warm across requests. Sampling gives a lower bound for very brief temporary files. Record the machine and its resource limits alongside results.

The per-request budgets were set from the recorded baseline before evaluating 1.0. Time permits 3× the baseline rounded up to seconds, with a one-second floor. Memory permits 1.6× rounded up to 16 MiB with a 64 MiB floor. Additional disk permits 1.6× rounded up to MiB with a 2 MiB floor. These are acceptance ceilings for the specified reference setup. Performance elsewhere depends on the host.
