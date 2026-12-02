// Only events emitted after the action can prove its notification.
export function retiredAfter(events, offset, epoch) {
  return events.slice(offset).some((event) => event.kind === "instance_ended" && event.epoch === epoch);
}
