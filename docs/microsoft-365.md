# Microsoft 365 calendar addon

[`addons/microsoft-calendar`](../addons/microsoft-calendar) connects Zeima to an Outlook calendar (Microsoft 365 or Outlook.com) through Microsoft Graph.

## Register the app with Microsoft

Whoever distributes Zeima does this once.

1. In the [Microsoft Entra admin center](https://entra.microsoft.com), open **App registrations → New registration**. For "Supported account types" pick work, school and personal accounts (the addon signs in at the `common` endpoint).
2. Under **Authentication → Add a platform → Mobile and desktop applications**, add the redirect URI `http://localhost`.
3. Under **API permissions**, add the delegated Microsoft Graph permissions `User.Read`, `Calendars.ReadWrite` and `offline_access`. Some organizations require an administrator to consent.
4. Copy the **Application (client) ID** and build the package with it:

```sh
ZEIMA_MICROSOFT_CLIENT_ID=<client id> addons/build.sh microsoft-calendar
```

No client secret is needed. The release workflow takes the id from the repository variable `ZEIMA_MICROSOFT_CLIENT_ID` and leaves the addon out of the release without it.

## What it does

Install the package under **Addons**, then click **Connect**. It syncs every 5 minutes, when the main window gets the focus (at most once a minute) and after a meeting or absence changes on the device.

| Setting | Default | Effect |
|---|---|---|
| Show Outlook events in the timesheet | on | Events from 30 days back to 60 days ahead; click one to track it. Zeima's own meetings are not shown twice. |
| Keep meeting answers the same | on | Answer in Zeima or in Outlook; the other follows. Answering in Zeima sends Outlook's reply to the organizer. If both changed between two syncs, Zeima's answer counts. |
| Write the meetings you organize to Outlook | off | Upcoming meetings (up to a year ahead) with invitations. Changes and cancellations follow. Microsoft emails the people asked. |
| Enter approved absences as out of office | off | From today to a year ahead. The title is a setting; the kind of absence is not written. Rejected and deleted absences are removed again. |

Meeting details in Zeima also list **what participants answered in Microsoft 365**. The organizer's Outlook knows everyone's answer, including people who do not use the addon; others see what Outlook tells them.

## How answers travel

Zeima lets people write only their own answer, so each person's addon syncs their own. Someone without the addon answers in Outlook (shown beside the meeting) or in Zeima.

An invitation is recognized by its time, its title and the organizer's email address.

Declining in Outlook usually removes the event. When an event the addon knew no longer exists and the meeting is unchanged in Zeima, the addon records **declined** and shows a notification. This also happens if the event was deleted for another reason; change the answer in Zeima if so. The removed event cannot be answered any more, so a later change of mind has to reach the organizer another way.

## Limits

- Changes made in Outlook to a meeting itself (time, title, attendees) are not copied into Zeima. The next change in Zeima overwrites them. An event deleted in Outlook stays deleted.
- A monthly meeting on the 29th to 31st: Zeima skips months without that day, Outlook moves it to the month's last day.
- A run makes at most 12 changes; with many meetings the rest follows in the next runs. Up to 500 events are read.
- Disconnecting or uninstalling leaves the events already written in Outlook.
- With two devices, events are found again by a hidden property, so they are not created twice.
- Invitations need the email addresses of the organization's directory, so writing meetings needs the Zeima server to be reachable.
- Organizations that restrict addons must allow `dev.zeima.microsoft-calendar` (Organization → Addons). Meeting data then goes to Microsoft.
