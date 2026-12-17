#!/bin/bash
# A CI job's memory and CPU use, from its cgroup (docs/handoff/2026-11-22-ubuntu-5900xt.md,
# "The memory monitor"): the Ubuntu runner's three 9 GB job slots and the GPU runner's 4 GB take
# all its RAM and job containers get no swap; a job's cores against its --cpus quota decide how
# many slots fit on the 5900XT's 32 threads
# (research/2026-11-23-ci-runner-layout/RECOMMENDATION.md).
#   job-memory.sh start     early in the job: records cpu.stat (usage_usec, nr_periods, nr_throttled,
#                           throttled_usec) and the time, then starts a background sampler that
#                           every PV_JOB_MEMORY_INTERVAL seconds (5; below 0.1, 5), for at most
#                           PV_JOB_MEMORY_MAX_SECONDS (5 h, above every job's timeout), reads
#                           memory.stat anon and cpu.stat usage_usec and keeps running maxima:
#                           anon, cores per interval (delta usage / delta time), and the count of
#                           intervals above 90% of cpu.max
#   job-memory.sh report    the job's last step (if: always()): stops the sampler and prints
#                           memory.peak, memory.events' oom and oom_kill, memory.stat's anon and
#                           file, cpu.max, the CPU used since start (usage, wall, average cores,
#                           throttled periods and time), then two summary lines for
#                           tools/dev/pv-ci-memory:
#                           "job-memory: peak=<bytes|n/a> anon=<..> anon_max=<..> samples=<n> oom_kill=<n|n/a>"
#                           "job-cpu: usage_usec=<n|n/a> wall_usec=<..> avg_cores=<x.xx|n/a> peak_cores=<..>
#                            quota_cores=<x.xx|max|n/a> nr_periods=<..> nr_throttled=<..> throttled_usec=<..>
#                            intervals=<n> hot=<n>" (one line; hot: intervals above 90% of the quota)
# throttled_usec sums over the CPUs throttled, so it can exceed wall time: judge the throttled
# share by nr_throttled / nr_periods.
# memory.peak counts page cache (ccache reads, the workspace) and memory.events' "max" rises on
# each cache reclaim, routine in a build: judge on oom_kill (must stay 0) and anon. End-of-job
# anon is not a peak; anon_max is sampled (a peak shorter than the interval can be missed).
# Never fails the job: every read is guarded and every path exits 0, so a runner without cgroup
# v2 memory and cpu files (cgroup v1, the Mac's Docker VM, an odd WSL distro) prints n/a; times
# come from bash 5's EPOCHREALTIME, n/a without it.
# Workflows call `bash "$GITHUB_WORKSPACE/scripts/ci/job-memory.sh" report || true`: the last
# step also runs when the checkout failed and this file is missing.
# The cgroup: this process's own from /proc/self/cgroup ("/" in a job container with its own
# cgroup namespace) below PYROVISION_CGROUP_ROOT (default /sys/fs/cgroup), else the root. The
# sampler's files go to $RUNNER_TEMP/pv-job-memory (/tmp in a job container), never the
# workspace (makepkg's chown, the artifacts); PV_JOB_MEMORY_DIR overrides it (tests).

root=${PYROVISION_CGROUP_ROOT:-/sys/fs/cgroup}
state=${PV_JOB_MEMORY_DIR:-${RUNNER_TEMP:-/tmp}/pv-job-memory}
interval=${PV_JOB_MEMORY_INTERVAL:-5}
max_seconds=${PV_JOB_MEMORY_MAX_SECONDS:-18000}
# At least 0.1 s: 0 would be a busy loop of forks
[[ $interval =~ ^[0-9]+(\.[0-9]+)?$ && ! $interval =~ ^0*(\.0[0-9]*)?$ ]] || interval=5
[[ $max_seconds =~ ^[0-9]+$ ]] || max_seconds=18000

# The folder /proc/self/cgroup names (v2's "0::<path>") when it has memory.stat, else the root
cgroup_path=
if [[ -z ${PYROVISION_CGROUP_ROOT:-} && -r /proc/self/cgroup ]]; then
  while IFS= read -r line; do
    [[ $line == 0::* ]] && cgroup_path=${line#0::}
  done 2>/dev/null < /proc/self/cgroup
fi
dir=$root
[[ -n $cgroup_path && $cgroup_path != / && -r $root$cgroup_path/memory.stat ]] && dir=$root$cgroup_path

# Microseconds from EPOCHREALTIME (its decimal separator can be a comma), else nothing
now_usec() {
  local t=${EPOCHREALTIME:-}
  t=${t//[!0-9]/}
  [[ ${#t} -ge 13 ]] && echo "$t"
  return 0
}

# cpu.stat into cpu_usage, cpu_periods, cpu_throttled, cpu_throttled_usec: digits or empty
# (globals, so the sampler needs no fork)
read_cpu() {
  local k v
  cpu_usage= cpu_periods= cpu_throttled= cpu_throttled_usec=
  [[ -r $dir/cpu.stat ]] || return 0
  while read -r k v _; do
    [[ $v =~ ^[0-9]+$ ]] || continue
    case $k in
      usage_usec) cpu_usage=$v ;;
      nr_periods) cpu_periods=$v ;;
      nr_throttled) cpu_throttled=$v ;;
      throttled_usec) cpu_throttled_usec=$v ;;
    esac
  done 2>/dev/null < "$dir/cpu.stat"
  return 0
}

# cpu.max into quota_us and period_us: digits, or quota_us=max (no quota), or both empty
read_quota() {
  local q p
  quota_us= period_us=
  [[ -r $dir/cpu.max ]] && read -r q p _ 2>/dev/null < "$dir/cpu.max" || return 0
  [[ $p =~ ^[1-9][0-9]*$ ]] || return 0
  if [[ $q == max ]]; then
    quota_us=max period_us=$p
  elif [[ $q =~ ^[1-9][0-9]*$ ]]; then
    quota_us=$q period_us=$p
  fi
  return 0
}

# Thousandths as "<int>.<2 digits>" (cores, seconds), for a number of digits; else n/a
milli() { [[ $1 =~ ^[0-9]+$ ]] && printf '%d.%02d' $(($1 / 1000)) $((($1 % 1000) / 10)) || printf 'n/a'; }
# Microseconds as seconds with two decimals, else n/a
secs() { [[ $1 =~ ^[0-9]+$ ]] && milli $(($1 / 1000)) || printf 'n/a'; }

# anon from memory.stat, digits only, else nothing
read_anon() {
  local k v
  [[ -r $dir/memory.stat ]] || return 0
  while read -r k v _; do
    [[ $k == anon && $v =~ ^[0-9]+$ ]] && { echo "$v"; return 0; }
  done 2>/dev/null < "$dir/memory.stat"
  return 0
}

# The background sampler: running maxima to $state/max ("<anon bytes> <anon samples> <seconds
# into the job> <peak millicores> <cpu intervals> <intervals above 90% of the quota>"), written
# to a new file and renamed over, so a reader never sees half a line. Ends on $state/stop, a
# TERM, $state gone, or max_seconds.
sample() {
  local max=0 n=0 at=0 a sp= start=$SECONDS pu= pt= t du dt mc peak=0 nc=0 hot=0 q=
  read_quota
  [[ $quota_us =~ ^[0-9]+$ ]] && q=$quota_us
  # The sleep runs in the background so a TERM ends the sampler and its sleep at once
  trap 'kill "$sp" 2>/dev/null; exit 0' TERM INT HUP
  echo "$$" > "$state/pid" 2>/dev/null || exit 0
  while [[ -d $state && ! -e $state/stop ]] && (( SECONDS - start < max_seconds )); do
    a=$(read_anon)
    read_cpu
    t=${EPOCHREALTIME:-}
    t=${t//[!0-9]/}
    if [[ -n $a ]]; then
      n=$((n + 1))
      (( a > max )) && { max=$a; at=$((SECONDS - start)); }
    fi
    if [[ -n $cpu_usage && ${#t} -ge 13 ]]; then
      if [[ -n $pu ]] && (( t > pt && cpu_usage >= pu )); then
        du=$((cpu_usage - pu)) dt=$((t - pt))
        mc=$((du * 1000 / dt))
        nc=$((nc + 1))
        (( mc > peak )) && peak=$mc
        [[ -n $q ]] && (( du * period_us * 10 >= dt * q * 9 )) && hot=$((hot + 1))
      fi
      pu=$cpu_usage pt=$t
    fi
    if [[ -n $a || -n $cpu_usage ]]; then
      { echo "$max $n $at $peak $nc $hot" > "$state/max.new" && mv -f "$state/max.new" "$state/max"; } 2>/dev/null || exit 0
    fi
    sleep "$interval" &
    sp=$!
    wait "$sp" || exit 0
  done
  exit 0
}

# The pid in $state/pid if it is still this script's sampler (not reused)
sampler_pid() {
  local pid cmd
  [[ -r $state/pid ]] || return 0
  read -r pid 2>/dev/null < "$state/pid" || return 0
  [[ $pid =~ ^[1-9][0-9]*$ ]] || return 0
  cmd=$(tr '\0' ' ' 2>/dev/null < "/proc/$pid/cmdline") || return 0
  [[ $cmd == *job-memory.sh*__sample* ]] && echo "$pid"
  return 0
}

start() {
  local t
  read_cpu
  if [[ -z $(read_anon) && -z $cpu_usage ]]; then
    echo "job-memory: no cgroup v2 memory.stat or cpu.stat in $dir: no sampler"
    return 0
  fi
  if [[ -n $(sampler_pid) ]]; then
    echo "job-memory: the sampler already runs (pid $(sampler_pid))"
    return 0
  fi
  rm -rf "$state" 2>/dev/null
  mkdir -p "$state" 2>/dev/null || { echo "job-memory: can't make $state: no sampler"; return 0; }
  # Start counters for report: "<usec> <usage> <periods> <throttled> <throttled usec>"
  t=$(now_usec)
  [[ -n $t && -n $cpu_usage ]] \
    && echo "$t $cpu_usage ${cpu_periods:--} ${cpu_throttled:--} ${cpu_throttled_usec:--}" > "$state/cpu0" 2>/dev/null
  # setsid if present, no descriptor shared with the step: the runner waits for the step's
  # output to close, so a sampler holding it would hold the step
  local -a cmd=(bash "${BASH_SOURCE[0]}" __sample)
  command -v setsid >/dev/null 2>&1 && cmd=(setsid "${cmd[@]}")
  # The sampler writes its own pid to $state/pid: with setsid's fork, $! would be setsid's
  "${cmd[@]}" </dev/null >/dev/null 2>&1 &
  echo "job-memory: job resources: sampling memory.stat anon and cpu.stat usage of $dir every ${interval} s (for at most ${max_seconds} s)"
  return 0
}

# Gone: no such pid, or a zombie. In a job container pid 1 (tail -f /dev/null) reaps no
# orphan, so the sampler stays a zombie after its TERM
gone() {
  local s
  kill -0 "$1" 2>/dev/null || return 0
  s=$(< "/proc/$1/stat") 2>/dev/null || return 1
  s=${s##*) }
  [[ ${s:0:1} == Z ]]
}

# The stop file first (the sampler ends at its next sample even if the signal is lost), then a
# TERM, then wait at most 3 s
stop_sampler() {
  local pid i
  [[ -d $state ]] || return 0
  : > "$state/stop" 2>/dev/null
  pid=$(sampler_pid)
  [[ -n $pid ]] || return 0
  kill -TERM "$pid" 2>/dev/null
  for ((i = 0; i < 30; i++)); do
    gone "$pid" && return 0
    sleep 0.1
  done
  kill -KILL "$pid" 2>/dev/null
  return 0
}

gib() { [[ $1 =~ ^[0-9]+$ ]] && awk -v b="$1" 'BEGIN { printf " (%.2f GiB)", b / 1073741824 }' 2>/dev/null; }

report() {
  local peak=n/a anon=n/a file= oom_kill=n/a anon_max=n/a samples=0 at= pk= nc= hot= k v m
  stop_sampler
  echo "job-memory: job resources (memory, CPU) of cgroup $dir"
  [[ -r $dir/memory.peak ]] && read -r v 2>/dev/null < "$dir/memory.peak" && [[ $v =~ ^[0-9]+$ ]] && peak=$v
  echo "memory.peak: $peak$(gib "$peak")"
  if [[ -r $dir/memory.events ]]; then
    while read -r k v _; do
      [[ $k == oom || $k == oom_kill ]] && [[ $v =~ ^[0-9]+$ ]] || continue
      echo "$k $v"
      [[ $k == oom_kill ]] && oom_kill=$v
    done 2>/dev/null < "$dir/memory.events"
  fi
  if [[ -r $dir/memory.stat ]]; then
    while read -r k v _; do
      [[ $k == anon || $k == file ]] && [[ $v =~ ^[0-9]+$ ]] || continue
      echo "$k $v$(gib "$v")"
      [[ $k == anon ]] && anon=$v
      [[ $k == file ]] && file=$v
    done 2>/dev/null < "$dir/memory.stat"
  fi
  if [[ -r $state/max ]] && read -r m samples at pk nc hot _ 2>/dev/null < "$state/max" \
      && [[ $m =~ ^[0-9]+$ && $samples =~ ^[1-9][0-9]*$ ]]; then
    anon_max=$m
    [[ $anon =~ ^[0-9]+$ ]] && (( anon > anon_max )) && anon_max=$anon
    echo "anon max: $anon_max$(gib "$anon_max"), $samples samples every ${interval} s, the highest ${at:-?} s after the sampler started"
  else
    samples=0
    echo "anon max: n/a (no sampler read memory.stat in this job)"
  fi
  echo "job-memory: peak=$peak anon=$anon anon_max=$anon_max samples=$samples oom_kill=$oom_kill"
  [[ $oom_kill =~ ^[0-9]+$ ]] && (( oom_kill > 0 )) \
    && echo "::warning::the kernel's OOM killer killed $oom_kill process(es) in this job (memory.events oom_kill)"
  report_cpu "$pk" "$nc" "$hot"
  rm -rf "$state" 2>/dev/null
  return 0
}

# report's CPU part: $1 peak millicores, $2 intervals, $3 intervals above 90% of the quota (from
# the sampler's file, empty without one); deltas since start's $state/cpu0
report_cpu() {
  local pk=$1 nc=$2 hot=$3 t0= u0= p0= n0= tu0= t1 usage=n/a wall=n/a avg=n/a quota=n/a
  local periods=n/a throttled=n/a tusec=n/a peak=n/a share=
  read_quota
  if [[ $quota_us == max ]]; then
    quota=max
    echo "cpu.max: max $period_us (no quota)"
  elif [[ -n $quota_us ]]; then
    quota=$(milli $((quota_us * 1000 / period_us)))
    echo "cpu.max: $quota_us $period_us ($quota cores)"
  else
    echo "cpu.max: n/a"
  fi
  read_cpu
  t1=$(now_usec)
  [[ -r $state/cpu0 ]] && read -r t0 u0 p0 n0 tu0 _ 2>/dev/null < "$state/cpu0"
  if [[ $t0 =~ ^[0-9]+$ && $t1 =~ ^[0-9]+$ ]] && (( t1 > t0 )); then
    wall=$((t1 - t0))
    [[ $u0 =~ ^[0-9]+$ && $cpu_usage =~ ^[0-9]+$ ]] && (( cpu_usage >= u0 )) \
      && usage=$((cpu_usage - u0)) avg=$(milli $(((cpu_usage - u0) * 1000 / wall)))
    [[ $p0 =~ ^[0-9]+$ && $cpu_periods =~ ^[0-9]+$ ]] && (( cpu_periods >= p0 )) && periods=$((cpu_periods - p0))
    [[ $n0 =~ ^[0-9]+$ && $cpu_throttled =~ ^[0-9]+$ ]] && (( cpu_throttled >= n0 )) && throttled=$((cpu_throttled - n0))
    [[ $tu0 =~ ^[0-9]+$ && $cpu_throttled_usec =~ ^[0-9]+$ ]] && (( cpu_throttled_usec >= tu0 )) \
      && tusec=$((cpu_throttled_usec - tu0))
    echo "cpu usage: $(secs "$usage") s over $(secs "$wall") s wall since the sampler started: $avg cores on average"
    [[ $periods =~ ^[1-9] && $throttled =~ ^[0-9]+$ ]] && share=" ($((throttled * 100 / periods))%)"
    echo "cpu throttled: $throttled of $periods periods$share, $(secs "$tusec") s throttled (summed over the CPUs)"
  else
    echo "cpu usage: n/a (no start in this job, or no cpu.stat or clock)"
  fi
  [[ $usage =~ ^[0-9]+$ ]] || usage=n/a
  [[ $tusec =~ ^[0-9]+$ ]] || tusec=n/a
  if [[ $pk =~ ^[0-9]+$ && $nc =~ ^[1-9][0-9]*$ && $hot =~ ^[0-9]+$ ]]; then
    peak=$(milli "$pk")
    echo "cores per ${interval} s: peak $peak, $hot of $nc intervals above 90% of the quota"
  else
    nc=0 hot=0
    echo "cores per ${interval} s: n/a (no full interval with two reads of cpu.stat in this job)"
  fi
  echo "job-cpu: usage_usec=$usage wall_usec=$wall avg_cores=$avg peak_cores=$peak quota_cores=$quota nr_periods=$periods nr_throttled=$throttled throttled_usec=$tusec intervals=$nc hot=$hot"
  return 0
}

case ${1:-} in
  start) start ;;
  report) report ;;
  __sample) sample ;;
  *) echo "job-memory.sh: start or report (got '${1:-}')" ;;
esac
exit 0
