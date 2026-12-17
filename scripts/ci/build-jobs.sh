#!/bin/bash
# Prints how many parallel compile jobs the engine build can run here: the memory this job may
# use (its cgroup limit, else the machine's RAM) at 2.5 GB per job, at most one per CPU, at least
# one. The heaviest engine files take up to 2.5 GB each to compile (docs/ci.md, "Resources"), so
# more jobs risk "Killed signal terminated program cc1plus".
#   build-jobs.sh             e.g. 3 on the Ubuntu runner (9 GB cap), 2 on GitHub's
#                             private-repo runner (8 GB, 2 CPUs), 4 on its public one
set -euo pipefail

per_job_kib=$((2500 * 1024))
limit_kib=
for f in /sys/fs/cgroup/memory.max /sys/fs/cgroup/memory/memory.limit_in_bytes; do
  [[ -r $f ]] || continue
  v=$(<"$f")
  # "max" (cgroup v2) or a huge number (v1) means no limit
  [[ $v =~ ^[0-9]+$ ]] && (( v < 1 << 60 )) && limit_kib=$((v / 1024))
  break
done
ram_kib=$(awk '/^MemTotal:/ {print $2}' /proc/meminfo)
[[ -n $limit_kib ]] && (( limit_kib < ram_kib )) && ram_kib=$limit_kib

jobs=$((ram_kib / per_job_kib))
cpus=$(nproc)
(( jobs > cpus )) && jobs=$cpus
(( jobs < 1 )) && jobs=1
echo "$jobs"
