import type { MeetingOccurrence } from '@/bindings'
import { meetingLook } from '@/lib/meetingStatus'

/** The colour of the person's answer, as in the desktop calendar; the organizer's counts as accepted. */
export const meetingColor = (o: MeetingOccurrence, me: string) =>
  meetingLook(o.meeting.userId === me ? 'accepted' : (o.myStatus ?? 'none')).borderColor
