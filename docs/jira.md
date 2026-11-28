# Jira add-on

`addons/jira` (`dev.zeima.jira`) links time entries to Jira issues and, if you turn it on, sends them as worklogs. One package works for every installation: nothing is set at build time, everything is entered in the app.

## Set up

1. Install the package on the Addons page.
2. Open its settings (gear button) and fill in:
   - **Jira address**: `https://example.atlassian.net` (Cloud) or the address of your own server, with its path if it has one (`https://tools.example.com/jira`).
   - **Kind of Jira**: *Automatic* treats `*.atlassian.net` as Cloud and everything else as Data Center. Choose *Cloud* by hand for a Cloud site under your own domain.
   - **Account email** (Cloud only).
3. Press **Save**. The form stays open while no token is saved.
4. Enter the token and press the token's own **Save**. Zeima asks in a window of its own, naming the server the token will be sent to.

**Cloud: API token.** Create one at `https://id.atlassian.com/manage-profile/security/api-tokens`. Zeima sends it with your email (`Authorization: Basic`) to `/rest/api/3`.

**Data Center / Server: personal access token.** Create one in your Jira profile under *Personal Access Tokens*. Zeima sends it (`Authorization: Bearer`) to `/rest/api/2`.

Saving the token or allowing an organization while signed in to Zeima makes the add-on that account's: it is then paused whenever that account is not signed in, and anyone else can only remove it (see [Which Zeima account an add-on belongs to](addons.md#which-zeima-account-an-add-on-belongs-to)). A token saved signed out stays the device's own and serves personal entries; organization entries still need a consent. Waiting worklogs stay queued while the add-on is paused.

## Use

- **Entry dialog**: the *Jira issue* field searches as you type. An issue key (`ABC-12`, any case) looks that issue up; anything else asks Jira's issue picker. Picking an issue stores its key and summary on the entry and, if the note is empty, uses the summary as the note.
- **Quick switch**: from three characters on, matching issues are offered. Choosing one starts the timer (after you pick an activity) with the issue and its summary as the note.
- Entries show the key as a chip; the summary is its tooltip. A link stays visible and can be removed when the add-on is disabled or uninstalled.

## Worklogs

Off until you turn on **Send time entries to Jira as worklogs**.

| Setting | Default | Meaning |
|---|---|---|
| Send time entries to Jira as worklogs | off | Turning it off stops everything, including waiting retries. |
| Which entries are sent | Personal workspace only | *Also organizations you allow below* additionally needs your consent per organization. |
| Send the entry's note with the worklog | off | The note is added to the worklog comment. |

**When.** Entry events only note what is to do; Zeima sends it a few seconds later (and retries at its tick, every 5 minutes).

**What is sent.** Your own stopped entries that carry a Jira issue and are at least 30 seconds long. Entries that already existed when you turned worklogs on (turning worklogs or the add-on off and on again counts anew) are not sent (a timer that was running then is not either; entries made afterwards, including the parts of a split or a duplicate, are). Time is rounded to the nearest minute, at least one (89 s becomes 1 minute, 90 s becomes 2). The start is sent in UTC. Jira adjusts the issue's remaining estimate automatically.

**Changes.** Changing an entry updates its worklog. Choosing another issue deletes the old worklog and creates a new one. Deleting the entry, removing the link or shortening it below 30 seconds deletes the worklog. Locked entries are sent too; the reference then lives only in the add-on's storage. An entry from before you turned worklogs on whose worklog no longer exists (deleted in Jira) is not sent again.

**One device.** Zeima tells add-ons only about changes made **on this device**. Changes that arrive by sync are not passed on by the device that receives them: they are the job of the device that made them, so turn worklogs on wherever you edit entries. A device that never saw an entry's worklog learns it from the entry's reference at its next tick (entries of the last 30 days); deleting an older entry there leaves its worklog in Jira.

**Missed deletions.** At every tick Zeima checks which entries it remembers a worklog for were deleted since you turned worklogs on (here, or on another device once the deletion has synced) and deletes their worklogs, after the same check as always. Only a recorded deletion counts: an entry that merely cannot be read (signed out, consent withdrawn) is left alone. Before deleting, Zeima looks the entry up again: one that is live (an edit made elsewhere brought it back) keeps its worklog, one it cannot tell about waits, and one that comes back after its worklog was deleted is sent again. Combining entries keeps the time: the remaining entry is sent if it took over the issue of a deleted one, even if it is older than the switch-on. If Zeima notices that it lost events while running, it compares the worklogs of entries of the last 30 days with those entries, 100 per tick. Changes lost when the app closes, new entries whose event was lost, and changes to entries known only from another device's reference are not replayed. A worklog is remembered for a year after its entry's start (at most 5,000, the newest); deleting an older entry leaves its worklog in Jira.

**No duplicates.** Each worklog's comment starts with `[zeima:<entry id>]`; do not remove it. Before creating one, Zeima looks for a marked worklog of yours on the issue and takes it over; if two devices created one at the same time, a later tick deletes all but the first. Zeima changes or deletes a worklog only after Jira shows that **you** wrote it and that it starts with the entry's marker. If you remove the marker, Zeima leaves that worklog alone and does not send a second one. A worklog reference to another Jira address is never touched.

**Retries.** A failed change is retried after 1, 5 and 30 minutes, then every 6 hours, and given up after 20 attempts with a notification (an attempt the app had to cut off counts). A *429* answer waits as long as Jira asks. A refused sign-in (401 or 403, which includes missing permission to log work) pauses all worklogs with one notification until you change a setting, the token or an organization consent. One run makes at most 10 requests; the rest, including the rest of a very long worklog list, follows at the next tick. Notifications are in English.

### Organizations

Entries of an organization's workspace are sent only if **both** *Which entries are sent* includes organizations **and** you allowed that organization under *Organization time entries* in the add-on settings. Zeima asks in a native window naming the organization and the server. Only then does the add-on receive anything from that workspace: your own entries that carry a Jira issue, with times and the issue (the note only if you turned that on and allowed it in Zeima's own window) and no project, activity or tags; after a link it knew of is removed it is told the entry's id and times so it can delete the worklog. The consent belongs to your Zeima account and to the address (changing scheme, host or port withdraws it), can be withdrawn there at any time, and is not offered if the organization's add-on rules refuse the add-on. Withdrawing it stops further sending; worklogs already in Jira stay. The worklog reference is written to the entry and syncs to the organization like the issue itself.

## What leaves the device

- What you type into the issue field, and into the quick switch (three characters or more, which includes searches for activities), goes to your Jira. Disable the add-on if the latter is not wanted.
- The token goes only to the address it was saved for. Changing the scheme, host or port deletes it; changing only the path keeps it.
- The issue key and summary are saved with the entry and synced with it. In an organization they are hidden from managers where the policy hides notes or shows only totals.
- With worklogs on: start time, duration, the entry's id (in the marker) and, if turned on, the note, to your Jira.

## Token storage

The token is kept in the operating system's keychain. It is never in the database, the add-on's configuration or shown again; the database records only that one is saved and for which address. Uninstalling the add-on deletes it. Plain `http` is accepted only for a private or local address you typed yourself, and is then sent unencrypted.

## Limits

- At most 20 results; a search that takes longer than 0.8 s is reported as too slow. The add-on still finishes it and remembers the result, so typing it again shows it.
- Results are cached for up to 5 minutes (50 searches), per address and account. The cache is also emptied when the address, deployment or email changes. A replaced token may see cached results until the next emptying.
- Without an address, token or (Cloud) email the add-on returns nothing. A refused token (401 or 403) is reported in the search field.
- Redirects are not followed, so enter the final address.
- An address must be a host name with a dot or an IP address; `localhost` and single-word host names cannot be used.

## API status

The endpoints and response fields were checked against Atlassian's published API descriptions (Cloud OpenAPI: issue picker, `myself`, worklog list/get/add/update/delete; Data Center 9.17: issue picker, `myself`, worklogs). The Data Center description lists no paging or `startedAfter` parameters for the worklog list; Zeima sends them and also copes with the whole list. The add-on has been tested against fakes only, **not against a real Jira**.
