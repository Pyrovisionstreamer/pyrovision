-- The TV app's android.os.Trace counters; the value is the frame number.
select c.ts as ts, t.upid as upid, p.name as process, t.name as counter, cast(c.value as int) as frame
from counter c join process_counter_track t on c.track_id = t.id left join process p using (upid)
where t.name in ('pv.submit', 'pv.release')
order by c.ts, c.id;
