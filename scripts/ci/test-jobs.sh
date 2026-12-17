#!/bin/bash
# Prints how many tests a job can run at once (engine's test job: ctest -j; host-app's build job:
# cargo test -- --test-threads): the CPUs this job may use, at most <cap> (default 8), at least
# one. That is the smaller of nproc (the CPUs it may be scheduled on) and its cgroup's CPU quota
# rounded up (Docker's --cpus, cpu.max; nproc alone doesn't see a quota). A fixed 8 on a 4-CPU
# runner made the package tests, which fork thousands of shells against fixed waits, time out
# (run 1145). What the script read goes to stderr.
#   test-jobs.sh [cap]        e.g. 8 on the Ubuntu runner (quota 10, cap 8), 4 on a 4-CPU runner
#                             (run 1213: "nproc 4, CPU quota 4")
# PYROVISION_CGROUP_ROOT stands in for /sys/fs/cgroup (to try a made-up cgroup).
set -euo pipefail

cap=${1:-8}
[[ $cap =~ ^[1-9][0-9]*$ ]] || { echo "test-jobs.sh: cap $cap?" >&2; exit 2; }
root=${PYROVISION_CGROUP_ROOT:-/sys/fs/cgroup}

cpus=$(nproc)
quota_cpus=
if [[ -r $root/cpu.max ]]; then
  # cgroup v2: "<quota> <period>" in microseconds, or "max <period>" for no quota
  read -r quota period < "$root/cpu.max"
elif [[ -r $root/cpu/cpu.cfs_quota_us && -r $root/cpu/cpu.cfs_period_us ]]; then
  # cgroup v1: a quota of -1 means none
  quota=$(<"$root/cpu/cpu.cfs_quota_us") period=$(<"$root/cpu/cpu.cfs_period_us")
else
  quota=max period=
fi
if [[ $quota =~ ^[0-9]+$ && $period =~ ^[1-9][0-9]*$ ]] && (( quota > 0 )); then
  quota_cpus=$(( (quota + period - 1) / period ))
fi

jobs=$cpus
[[ -n $quota_cpus ]] && (( quota_cpus < jobs )) && jobs=$quota_cpus
(( jobs > cap )) && jobs=$cap
(( jobs < 1 )) && jobs=1
echo "test-jobs.sh: nproc $cpus, CPU quota ${quota_cpus:-none}, cap $cap: $jobs at a time" >&2
echo "$jobs"
