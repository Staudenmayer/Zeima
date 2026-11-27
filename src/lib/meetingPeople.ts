import type { AddonMeetingResponse, MeetingOccurrence } from '@/bindings'

export type Answer = 'organizer' | 'accepted' | 'tentative' | 'declined' | 'waiting'

/** Ring colour of each answer around a person's picture. */
export const ANSWER_COLORS: Record<Answer, string> = {
  organizer: '#3b82f6',
  accepted: '#22c55e',
  tentative: '#f59e0b',
  declined: '#ef4444',
  waiting: '#9ca3af',
}

/** Everyone who takes part in one date of a meeting — the organizer first — with what they answered. */
export function participantsOf(o: MeetingOccurrence): { userId: string; answer: Answer }[] {
  const answerOf = (id: string): Answer => o.responses.find((r) => r.userId === id)?.status ?? 'waiting'
  return [{ userId: o.meeting.userId, answer: 'organizer' }, ...o.meeting.attendeeIds.map((id) => ({ userId: id, answer: answerOf(id) }))]
}

export interface ExternalAnswerSource {
  addonId: string
  addonName: string
  answers: (AddonMeetingResponse & { answer: Answer; color: string })[]
}

/** The answers addons report, one group per addon, in Zeima's words for an answer. */
export function externalAnswers(responses: AddonMeetingResponse[]): ExternalAnswerSource[] {
  const sources = new Map<string, ExternalAnswerSource>()
  for (const r of responses) {
    const answer: Answer = r.status === 'accepted' || r.status === 'tentative' || r.status === 'declined' ? r.status : 'waiting'
    const source = sources.get(r.addonId) ?? { addonId: r.addonId, addonName: r.addonName, answers: [] }
    source.answers.push({ ...r, answer, color: ANSWER_COLORS[answer] })
    sources.set(r.addonId, source)
  }
  return [...sources.values()]
}
