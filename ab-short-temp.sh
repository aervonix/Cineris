#!/usr/bin/env bash
# Measurement only, not for merging: the head side's tests make their
# folders under a temporary directory two levels shallower than the CI
# job's, on the same disk.
set -eu
short="${RUNNER_TEMP:0:2}\\t"
mkdir -p "${RUNNER_TEMP:0:2}/t"
echo "TEMP=$short" >> "$CINERIS_AB_ENV"
echo "TMP=$short" >> "$CINERIS_AB_ENV"
echo "short TEMP: $short"
