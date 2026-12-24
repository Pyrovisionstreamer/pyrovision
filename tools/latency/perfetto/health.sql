-- What was lost, and what perfetto_frames.py needs to know to trust the rest.
-- Ring buffer and ftrace overruns are only 'info' to trace_processor, so they are named here.
-- misplaced_end_event is about how slices nest, which nothing here reads.
select 'lost' as kind, name, sum(value) as value from stats
where value > 0 and name != 'misplaced_end_event' and (
  severity = 'data_loss'
  or (severity = 'error' and name glob 'clock_sync*')
  or name in ('ftrace_cpu_overrun_delta', 'traced_buf_chunks_overwritten', 'traced_buf_chunks_discarded',
              'traced_patches_discarded', 'tokenizer_skipped_packets'))
group by name
union all
select 'info', 'buffer_bytes', ifnull(sum(value), 0) from stats where name = 'traced_buf_buffer_size'
union all
select 'info', 'surfaceflinger_slices', count(*)
from slice s join thread_track t on s.track_id = t.id join thread using (utid) join process p using (upid)
where p.name glob '*surfaceflinger*';
