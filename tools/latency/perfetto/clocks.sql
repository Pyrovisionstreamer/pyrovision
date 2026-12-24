-- One row per clock snapshot that has both clocks. Trace times are BOOTTIME.
select b.snapshot_id as snapshot_id, b.clock_value as boottime_ns, m.clock_value as monotonic_ns
from clock_snapshot b join clock_snapshot m using (snapshot_id)
where b.clock_name = 'BOOTTIME' and m.clock_name = 'MONOTONIC'
order by boottime_ns;
