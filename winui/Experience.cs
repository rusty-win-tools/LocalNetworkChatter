using System.Text;
using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly DispatcherTimer roomTimer = new() { Interval = TimeSpan.FromMilliseconds(350) };

    partial void OnPreviewClosed() => roomTimer.Stop();

    private sealed record ChatLine(long Id, string Author, string Text, bool Mine);

    private static StackPanel ChatStack(params UIElement[] children)
    {
        var stack = new StackPanel { Spacing = 9 };
        foreach (var child in children) stack.Children.Add(child);
        return stack;
    }

    private static TextBlock ChatNote(string text = "")
    {
        var note = Caption(text);
        note.TextWrapping = TextWrapping.Wrap;
        return note;
    }

    private static Grid ChatWithActions(FrameworkElement content, FrameworkElement actions)
    {
        var row = new Grid { ColumnSpacing = 10 };
        row.ColumnDefinitions.Add(new ColumnDefinition());
        row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        Grid.SetColumn(actions, 1);
        row.Children.Add(content);
        row.Children.Add(actions);
        return row;
    }

    private static TextBlock ChatText(string text = "") => new()
    {
        Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true,
    };

    private static string Field(JsonElement item, string key) => item.GetProperty(key).GetString() ?? "";

    private void CopyPrivately(string value)
    {
        var content = new DataPackage();
        content.SetText(value);
        if (!Clipboard.SetContentWithOptions(content, new ClipboardContentOptions
        {
            IsAllowedInHistory = false, IsRoamable = false,
        })) throw new InvalidOperationException("Clipboard busy. Try again.");
        Notify("Copied. Share privately and clear the clipboard when done.", InfoBarSeverity.Success);
    }

    private void BuildPages()
    {
        var setupName = new TextBox { Header = "Your display name", MaxLength = 64, PlaceholderText = "Visible to everyone in this room" };
        var setupIp = new TextBox { Header = "This PC’s private IPv4 address", MaxLength = 64, PlaceholderText = "Enter an exact address, without a port" };
        var invitation = new PasswordBox
        {
            Header = "Private invitation", MaxLength = 160, PlaceholderText = "Paste the full RLC1- invitation",
            Visibility = Visibility.Collapsed,
        };
        var mode = new ComboBox
        {
            Header = "Connection", ItemsSource = new[] { "Start a room", "Join a room" }, SelectedIndex = 0,
            HorizontalAlignment = HorizontalAlignment.Stretch
        };
        var setupHelp = ChatNote();
        var setupRole = Heading("");
        var setupAdvice = ChatText();
        var roomTitle = Heading("Connecting…");
        roomTitle.TextWrapping = TextWrapping.Wrap;
        var roomNote = ChatNote();
        roomNote.IsTextSelectionEnabled = true;
        var stateProgress = new ProgressBar { IsIndeterminate = true, Visibility = Visibility.Collapsed };
        AutomationProperties.SetName(stateProgress, "Connecting or disconnecting");
        var historyNote = ChatNote();
        var find = new TextBox { PlaceholderText = "Find a message or person (Ctrl+F)", MaxLength = 255 };
        AutomationProperties.SetName(find, "Search messages in this room");
        var mineOnly = new CheckBox { Content = "Mine only" };
        var lines = ChatStack();
        lines.Spacing = 7;
        var emptyRoom = RustyUi.Empty("\uE8BD", "No messages yet", "Only messages sent while you’re here appear in this window.");
        var noMatches = RustyUi.Empty("\uE721", "No matching messages", "Try a different search or choose Latest to clear both filters.");
        noMatches.Visibility = Visibility.Collapsed;
        var timeline = new ScrollViewer
        {
            Content = ChatStack(emptyRoom, noMatches, lines), HorizontalScrollMode = ScrollMode.Disabled,
            Padding = new Thickness(0, 0, 6, 0)
        };
        AutomationProperties.SetName(timeline, "Room messages");
        var people = ChatStack();
        var detailedPeople = ChatStack();
        var count = Heading("People");
        var detailCount = Heading("People");
        var compactRoster = RustyUi.Cell("", muted: true);
        var peopleColumn = new ColumnDefinition();
        var sidebar = Card(new ScrollViewer { Content = ChatStack(count, people) });
        var noPeople = ChatNote("Participants appear here when you connect.");
        var rosterCard = Card(ChatStack(detailCount, noPeople, detailedPeople));
        rosterCard.VerticalAlignment = VerticalAlignment.Top;
        var address = ChatText();
        var connection = Heading("Offline");
        connection.TextWrapping = TextWrapping.Wrap;
        var liveSecret = ChatText();
        var draft = new TextBox
        {
            AcceptsReturn = true, TextWrapping = TextWrapping.Wrap, PlaceholderText = "Write a message…   Enter for a new line",
            MaxLength = 4000, MinHeight = 66, MaxHeight = 118,
        };
        AutomationProperties.SetName(draft, "Message");
        var parkedHint = ChatText("A draft from a previous room is kept in memory. You can review it after connecting. Nothing will be sent automatically.");
        parkedHint.Visibility = Visibility.Collapsed;
        var parkedActions = ChatStack();
        parkedActions.Visibility = Visibility.Collapsed;
        var retainDraft = new CheckBox
        {
            Content = new TextBlock { Text = "Keep draft in memory when using Edit setup", TextWrapping = TextWrapping.Wrap },
            Visibility = Visibility.Collapsed
        };
        AutomationProperties.SetName(retainDraft, "Keep draft in memory when using Edit setup");
        var sendNote = ChatNote();
        var conversation = new ScrollViewer { Visibility = Visibility.Collapsed };
        var chat = new Grid();
        var setup = new ScrollViewer();
        var detailsScroll = new ScrollViewer();
        int memberCount = 0;
        uint? shownSelf = null;
        Button RoomPage(string text, int page) => ActionButton(text, () =>
        {
            GoTo(page);
            return Task.CompletedTask;
        });

        void FitRoster()
        {
            double width = conversation.ActualWidth;
            bool showSide = memberCount > 0 && width >= 780;
            sidebar.Visibility = ShowIf(showSide);
            compactRoster.Visibility = ShowIf(memberCount > 0 && !showSide);
            peopleColumn.Width = new GridLength(showSide ? Math.Clamp(width * .24, 196, 272) : 0);
        }
        conversation.SizeChanged += (_, _) => FitRoster();

        void ClearPeople()
        {
            memberCount = 0;
            shownSelf = null;
            count.Text = detailCount.Text = "People · 0/8";
            compactRoster.Text = "";
            ToolTipService.SetToolTip(compactRoster, null);
            people.Children.Clear();
            detailedPeople.Children.Clear();
            noPeople.Visibility = Visibility.Visible;
            FitRoster();
        }
        long generation = 0, revision = -1, last = 0, ack = 0, declined = 0;
        bool polling = false, pending = false, stopping = false, sending = false, starting = false;
        bool unconfirmed = false, localOnly = false, hasOlder = false;
        string stage = "idle", ip = "", parked = "";
        bool parkedUnconfirmed = false;
        JsonElement roster = default;
        CanClosePreviewAsync = async () => stage == "idle" && !starting && parked.Length == 0 || await ConfirmAsync("Close Chatter?",
            "This disconnects the room and discards messages, invitations and any draft. There’s no saved transcript.", "Close");

        async Task Start()
        {
            if (starting || stage != "idle") return;
            bool join = mode.SelectedIndex == 1;
            var request = new
            {
                op = join ? "join" : "host", name = setupName.Text, address = setupIp.Text.Trim(),
                invitation = join ? invitation.Password : null, confirmed = true,
            };
            string warning = join ? "The host sees and distributes messages. Check the people list before sending." :
                "Start a listener on this address, TCP 47381. Anyone with the invitation and access to this address can join.";
            if (!await ConfirmAsync($"{(join ? "Join" : "Host")} at {request.address}?", warning, join ? "Join room" : "Start room")) return;
            starting = true;
            setup.IsEnabled = false;
            try
            {
                await CallAsync(request);
                invitation.Password = "";
                stage = "starting";
                revision = -1;
                roomTimer.Start();
                await Poll();
            }
            finally { starting = false; setup.IsEnabled = true; }
        }

        var connect = new Button { Content = "Start room", Style = StyleFor("AccentButtonStyle") };
        void DescribeMode()
        {
            bool join = mode.SelectedIndex == 1;
            setupIp.Header = join ? "Host’s private IPv4 address" : "This PC’s private IPv4 address";
            setupHelp.Text = join ? "Use the exact address and invitation sent by your host over a trusted channel." :
                "Find your IPv4 address in Windows Settings → Network & internet → Wi-Fi or Ethernet → Properties.";
            setupRole.Text = join ? "Before you join" : "Inviting guests";
            setupAdvice.Text = join
                ? "Choose a distinct name. The host sees and distributes messages. Check who is in the room before you send."
                : "Once the room opens, use Room details to share your address and fresh invitation privately. Stop the room to revoke access.";
            invitation.Visibility = ShowIf(join);
            connect.Content = join ? "Join room" : "Start room";
        }
        mode.SelectionChanged += (_, _) =>
        {
            setupIp.Text = invitation.Password = "";
            DescribeMode();
        };
        DescribeMode();
        var setupForm = Card(ChatStack(Heading("Private text room"), RustyUi.Pair(mode, setupName, 440, .8),
            setupIp, setupHelp, invitation, parkedHint, RustyUi.Toolbar(connect, RustyUi.Badge("Ctrl+Enter"))));
        var setupInfo = Card(ChatStack(setupRole, setupAdvice,
            RustyUi.Inset(ChatStack(Label("Offline until you connect"),
                ChatNote("Use a trusted network. Each room supports up to eight people on private IPv4 or loopback. No discovery, accounts, cloud relay or automatic reconnect."))),
            RoomPage("Open guide", 2)));
        setupForm.VerticalAlignment = setupInfo.VerticalAlignment = VerticalAlignment.Top;
        setup.Content = RustyUi.Pair(setupForm, setupInfo, 730, 1.4);

        var send = new Button { Content = "Send", Style = StyleFor("AccentButtonStyle") };
        var copyDraft = ActionButton("Copy draft", () => { CopyPrivately(draft.Text); return Task.CompletedTask; });
        copyDraft.Visibility = Visibility.Collapsed;
        async Task Send()
        {
            if (sending || pending || stopping || memberCount < 2 || !send.IsEnabled || string.IsNullOrWhiteSpace(draft.Text)) return;
            sending = true;
            draft.IsReadOnly = true;
            try
            {
                await CallAsync(new { op = "send", generation, ack, people = roster, message = draft.Text });
                pending = true;
                await Poll();
            }
            finally
            {
                sending = false;
                UpdateComposer();
            }
        }

        void UpdateComposer()
        {
            bool ended = stage == "ended";
            bool live = stage is "hosting" or "joined";
            var text = draft.Text.ReplaceLineEndings("\n");
            int chars = text.EnumerateRunes().Count();
            int rows = text.Count(c => c == '\n') + 1;
            bool tooLong = chars > 2000 || rows > 24;
            draft.IsReadOnly = !live || pending || stopping || sending;
            draft.Visibility = ShowIf(!ended || chars > 0);
            copyDraft.Visibility = ShowIf(ended && chars > 0);
            retainDraft.Visibility = ShowIf(ended && chars > 0);
            parkedHint.Visibility = ShowIf(parked.Length > 0);
            parkedActions.Visibility = ShowIf(live && !stopping && parked.Length > 0);
            send.Visibility = ShowIf(live && !stopping);
            send.IsEnabled = !draft.IsReadOnly && !tooLong && memberCount >= 2 && !string.IsNullOrWhiteSpace(text);
            sendNote.Text = ended ? unconfirmed ? "Unconfirmed · this message may already have arrived." :
                chars > 0 ? "Unsent draft · copy it before clearing." : "No saved transcript. Copy any messages you need before clearing." :
                stopping ? "Disconnecting…" : pending || sending ? "Waiting for the host to confirm…" :
                tooLong ? "Shorten your message to 2,000 characters and 24 lines." :
                memberCount < 2 ? $"Waiting for a guest   ·   {chars:N0}/2,000" :
                $"Ctrl+Enter sends   ·   {chars:N0}/2,000   ·   {rows}/24 lines";
        }
        draft.TextChanged += (_, _) => UpdateComposer();

        parkedActions.Children.Add(RustyUi.Toolbar(Caption("Earlier draft · in memory"), ActionButton("Restore to editor", async () =>
        {
            if (parked.Length == 0 || draft.IsReadOnly) return;
            if (draft.Text.Length > 0) throw new InvalidOperationException("Finish or clear the current draft first.");
            var current = roster;
            if (!await ConfirmAsync("Bring this earlier draft into the editor?",
                (parkedUnconfirmed ? "It may already have arrived in the previous room. " : "") +
                "Check who is here before sending. Nothing is sent by restoring it.", "Restore to editor")) return;
            if (draft.IsReadOnly || draft.Text.Length > 0 || current.GetRawText() != roster.GetRawText()) return;
            draft.Text = parked;
            parked = "";
            UpdateComposer();
            draft.Focus(FocusState.Programmatic);
        }), ActionButton("Discard", async () =>
        {
            if (!await ConfirmAsync("Discard the earlier draft?", "The current conversation and editor are unaffected.", "Discard")) return;
            parked = "";
            UpdateComposer();
        })));

        void ResetRoom(bool editSetup)
        {
            roomTimer.Stop();
            stage = "idle";
            last = ack = declined = 0;
            pending = stopping = unconfirmed = hasOlder = localOnly = false;
            roster = default;
            lines.Children.Clear();
            ClearPeople();
            mineOnly.IsChecked = false;
            retainDraft.IsChecked = false;
            find.Text = draft.Text = invitation.Password = liveSecret.Text = ip = "";
            FilterTranscript();
            UpdateComposer();
            if (!editSetup) setupIp.Text = setupName.Text = "";
            connection.Text = "Offline";
            address.Text = "Start or join a room from Chat.";
            conversation.Visibility = Visibility.Collapsed;
            setup.Visibility = Visibility.Visible;
            GoTo(0);
            if (editSetup)
            {
                if (mode.SelectedIndex == 1) invitation.Focus(FocusState.Programmatic);
                else setupIp.Focus(FocusState.Programmatic);
                Notify("Check the address and name before connecting. Invitations are never reused.");
            }
        }

        async Task ClearRoom(bool editSetup)
        {
            if (stage != "ended") return;
            bool retain = editSetup && retainDraft.IsChecked == true && draft.Text.Length > 0;
            if (!await ConfirmAsync(editSetup ? "Return to setup?" : "Clear this chat?",
                "Discard the conversation. " +
                (retain ? "Keep the current draft in this window only, replacing any earlier draft. " : "Discard this room’s draft. ") +
                (editSetup ? "Keep the name and address for editing. Nothing will connect." : "Remove connection details and any earlier draft."),
                editSetup ? "Edit setup" : "Clear & return")) return;
            if (!localOnly) await CallAsync(new { op = "clear", generation });
            if (retain)
            {
                parked = draft.Text;
                parkedUnconfirmed = unconfirmed;
            }
            else if (!editSetup) parked = "";
            ResetRoom(editSetup);
        }

        async Task EndRoom()
        {
            if (stage == "ended")
            {
                await ClearRoom(false);
                return;
            }
            bool hosting = stage == "hosting";
            if (!await ConfirmAsync(hosting ? "Stop this room?" : "Disconnect?",
                (hosting ? "Everyone will disconnect and the invitation will expire." : "Your connection will close.") +
                " The conversation stays visible until cleared.", hosting ? "Stop room" : "Disconnect")) return;
            await CallAsync(new { op = "stop", generation });
            liveSecret.Text = "";
            stopping = true;
            UpdateComposer();
        }

        var stop = ActionButton("Cancel", EndRoom);
        var retry = ActionButton("Edit setup", () => ClearRoom(true));
        retry.Visibility = Visibility.Collapsed;
        var showCode = ActionButton("Reveal invitation", async () =>
        {
            if (liveSecret.Text.Length > 0) liveSecret.Text = "";
            else
            {
                var value = await CallAsync(new { op = "invite", generation });
                if (stage == "hosting" && !stopping && detailsScroll.Visibility == Visibility.Visible)
                    liveSecret.Text = value.GetString();
            }
        });
        var invitationPanel = RustyUi.Inset(liveSecret);
        invitationPanel.Visibility = Visibility.Collapsed;
        liveSecret.RegisterPropertyChangedCallback(TextBlock.TextProperty, (_, _) =>
        {
            bool revealed = !string.IsNullOrEmpty(liveSecret.Text);
            showCode.Content = revealed ? "Hide invitation" : "Reveal invitation";
            invitationPanel.Visibility = ShowIf(revealed);
        });
        var sharing = ChatStack(ChatNote("Give both items to your guests privately. Stop the room to revoke access."),
            RustyUi.Toolbar(ActionButton("Copy address", () => { CopyPrivately(ip); return Task.CompletedTask; }),
                ActionButton("Copy invitation", async () =>
                {
                    var value = await CallAsync(new { op = "invite", generation });
                    CopyPrivately(value.GetString() ?? throw new InvalidOperationException("No invitation available."));
                }), showCode), invitationPanel);
        sharing.Visibility = Visibility.Collapsed;
        address.Text = "Start or join a room from Chat.";
        var connectionCard = Card(ChatStack(connection, address, sharing, RoomPage("Back to chat", 0)));
        var privacyCard = Card(ChatStack(Heading("What stays private"),
            ChatText("Noise NKpsk0 pairs each guest directly with the host. This is not guest-to-guest end-to-end encryption. Names aren’t verified."),
            ChatText("New participants get no earlier messages. Up to 200 events stay in memory here. The app does not save invitations, names or transcripts."),
            ChatText("A confirmation means the room accepted the message, not that everyone read it. Other participants may keep copies.")));
        detailsScroll.Content = ChatStack(RustyUi.Pair(connectionCard, rosterCard, 690, 1.28), privacyCard);
        connectionCard.VerticalAlignment = VerticalAlignment.Top;
        detailsScroll.RegisterPropertyChangedCallback(UIElement.VisibilityProperty, (_, _) =>
        {
            if (detailsScroll.Visibility != Visibility.Visible) liveSecret.Text = "";
        });

        void FilterTranscript()
        {
            int visible = 0;
            string term = find.Text.Trim();
            foreach (FrameworkElement row in lines.Children)
            {
                if (row.Tag is not ChatLine item) continue;
                bool match = (mineOnly.IsChecked != true || item.Mine) &&
                    (item.Author.Contains(term, StringComparison.OrdinalIgnoreCase) || item.Text.Contains(term, StringComparison.OrdinalIgnoreCase));
                row.Visibility = ShowIf(match);
                if (match) visible++;
            }
            emptyRoom.Visibility = ShowIf(lines.Children.Count == 0);
            noMatches.Visibility = ShowIf(lines.Children.Count > 0 && visible == 0);
            historyNote.Visibility = ShowIf(lines.Children.Count > 0);
            historyNote.Text = $"{visible} of {lines.Children.Count} events   ·   {(hasOlder ? "Latest 200 only" : "In memory only")}";
        }

        void ShowLatest()
        {
            mineOnly.IsChecked = false;
            find.Text = "";
            FilterTranscript();
            timeline.DispatcherQueue.TryEnqueue(() => timeline.ChangeView(null, timeline.ScrollableHeight, null, true));
        }

        find.TextChanged += (_, _) => FilterTranscript();
        mineOnly.Click += (_, _) => FilterTranscript();
        void RenderLines(JsonElement value)
        {
            var first = value.GetProperty("first").GetInt64();
            while (lines.Children.Count > 0 && lines.Children[0] is FrameworkElement { Tag: ChatLine old } && old.Id < first)
                lines.Children.RemoveAt(0);
            bool follow = timeline.ScrollableHeight - timeline.VerticalOffset < 50;
            foreach (var entry in value.GetProperty("events").EnumerateArray())
            {
                string author = Field(entry, "author");
                string time = Field(entry, "time");
                string text = Field(entry, "text");
                bool mine = entry.GetProperty("mine").GetBoolean();
                FrameworkElement item;
                if (author.Length == 0)
                {
                    var notice = ChatNote($"{time}   ·   {text}");
                    notice.TextAlignment = TextAlignment.Center;
                    notice.IsTextSelectionEnabled = true;
                    item = notice;
                }
                else
                {
                    var heading = ChatNote($"{author}{(mine ? " · You" : "")}{(entry.GetProperty("host").GetBoolean() ? " · Host" : "")}   ·   {time}");
                    var message = ChatText(text);
                    var menu = new MenuFlyout();
                    var copy = new MenuFlyoutItem { Text = "Copy message" };
                    copy.Click += async (_, _) => await GuardAsync(() => { CopyPrivately(text); return Task.CompletedTask; });
                    menu.Items.Add(copy);
                    message.ContextFlyout = menu;
                    var content = ChatStack(heading, message);
                    content.Spacing = 3;
                    var bubble = mine ? RustyUi.Inset(content) : Card(content);
                    bubble.MaxWidth = 680;
                    bubble.Padding = new Thickness(12, 8, 12, 8);
                    bubble.ContextFlyout = menu;
                    bubble.HorizontalAlignment = mine ? HorizontalAlignment.Right : HorizontalAlignment.Left;
                    bubble.Margin = mine ? new Thickness(38, 0, 0, 0) : new Thickness(0, 0, 38, 0);
                    item = bubble;
                }
                item.Tag = new ChatLine(entry.GetProperty("id").GetInt64(), author, text, mine);
                lines.Children.Add(item);
            }
            var latest = value.GetProperty("last").GetInt64();
            hasOlder = value.GetProperty("omitted").GetBoolean();
            FilterTranscript();
            if (follow && latest > last && find.Text.Length == 0 && mineOnly.IsChecked != true)
                timeline.DispatcherQueue.TryEnqueue(() => timeline.ChangeView(null, timeline.ScrollableHeight, null, true));
            last = latest;
        }

        void RenderPeople(JsonElement value)
        {
            var participants = value.GetProperty("people");
            var me = value.GetProperty("me").GetUInt32();
            if (shownSelf == me && roster.ValueKind == JsonValueKind.Array && roster.GetRawText() == participants.GetRawText()) return;
            roster = participants;
            ClearPeople();
            shownSelf = me;
            memberCount = participants.GetArrayLength();
            if (memberCount == 0) return;
            noPeople.Visibility = Visibility.Collapsed;
            count.Text = detailCount.Text = $"People · {memberCount}/8";
            var head = RustyUi.Inset(RustyUi.Cells(
                (RustyUi.Cell("Display name", muted: true), 1.6), (RustyUi.Cell("Role", muted: true), 1)));
            head.Padding = new Thickness(12, 6, 12, 6);
            detailedPeople.Children.Add(head);
            var names = new List<string>();
            foreach (var person in participants.EnumerateArray())
            {
                uint id = person.GetProperty("id").GetUInt32();
                string name = Field(person, "name");
                string role = (id == 1 ? "Host" : "Guest") + (id == me ? " · You" : "");
                names.Add($"{name} ({role})");
                var member = ChatStack(ChatText(name), ChatNote(role));
                member.Spacing = 1;
                people.Children.Add(member);
                var row = RustyUi.Cells((ChatText(name), 1.6), (ChatNote(role), 1));
                row.Padding = new Thickness(12, 3, 12, 3);
                detailedPeople.Children.Add(row);
            }
            compactRoster.Text = $"{count.Text}   ·   {string.Join(", ", names)}";
            ToolTipService.SetToolTip(compactRoster, string.Join("\n", names));
            FitRoster();
        }

        async Task Poll()
        {
            if (polling || stage == "idle") return;
            polling = true;
            try
            {
                var value = await CallAsync(new { op = "poll", generation, revision, since = last });
                if (value.ValueKind == JsonValueKind.Null) return;
                bool firstConnection = stage == "starting";
                stage = Field(value, "stage");
                if (stage == "idle")
                {
                    roomTimer.Stop();
                    localOnly = true;
                    stage = "ended";
                    unconfirmed = pending || sending;
                    pending = stopping = false;
                    ClearPeople();
                    liveSecret.Text = ip = "";
                    setup.Visibility = sharing.Visibility = stateProgress.Visibility = Visibility.Collapsed;
                    conversation.Visibility = retry.Visibility = Visibility.Visible;
                    roomTitle.Text = connection.Text = "Disconnected";
                    address.Text = "No active connection.";
                    roomNote.Text = "The chat engine restarted. Messages and your draft remain here until you clear them.";
                    stop.Content = "Clear & return";
                    stop.IsEnabled = true;
                    UpdateComposer();
                    GoTo(0);
                    return;
                }
                generation = value.GetProperty("generation").GetInt64();
                revision = value.GetProperty("revision").GetInt64();
                stopping = value.GetProperty("stopping").GetBoolean();
                pending = value.GetProperty("pending").GetBoolean();
                unconfirmed = value.GetProperty("unconfirmed").GetBoolean();
                long nextAck = value.GetProperty("ack").GetInt64();
                long nextDeclined = value.GetProperty("declined").GetInt64();
                bool accepted = nextAck > ack;
                if (accepted) draft.Text = "";
                if (nextDeclined > declined) Notify("Nobody was connected. Your draft is still here.", InfoBarSeverity.Warning);
                ack = nextAck;
                declined = nextDeclined;
                bool host = stage == "hosting", ended = stage == "ended";
                ip = Field(value, "address");
                setup.Visibility = Visibility.Collapsed;
                conversation.Visibility = Visibility.Visible;
                sharing.Visibility = ShowIf(host && !stopping);
                stateProgress.Visibility = ShowIf(stage == "starting" || stopping);
                stop.Content = ended ? "Clear & return" : host ? "Stop room" : stage == "starting" ? "Cancel" : "Leave room";
                stop.IsEnabled = !stopping;
                retry.Visibility = ShowIf(ended);
                roomTitle.Text = stopping ? "Disconnecting…" : stage switch
                {
                    "hosting" => "Hosting a private room",
                    "joined" => "Paired with host",
                    "ended" => "Disconnected",
                    _ => "Preparing a secure connection…",
                };
                connection.Text = roomTitle.Text;
                address.Text = ip.Length == 0 ? "No active connection." : $"{ip}   ·   TCP 47381   ·   Encrypted text only";
                roomNote.Text = ended ? Field(value, "reason") : host ? "Share your address and invitation from Room details." :
                    stage == "joined" ? $"Connected to {ip} · Check who is here before sharing." : "No automatic retries.";
                if (!host || stopping) liveSecret.Text = "";
                RenderPeople(value);
                RenderLines(value);
                UpdateComposer();
                if ((accepted || firstConnection) && !draft.IsReadOnly && chat.Visibility == Visibility.Visible)
                    draft.Focus(FocusState.Programmatic);
                if (ended)
                {
                    roomTimer.Stop();
                    if (chat.Visibility != Visibility.Visible) GoTo(0);
                    if (value.GetProperty("problem").GetBoolean()) Notify(roomNote.Text, InfoBarSeverity.Error);
                }
            }
            finally { polling = false; }
        }

        connect.Click += async (_, _) =>
        {
            connect.IsEnabled = false;
            try { await GuardAsync(Start); }
            finally { connect.IsEnabled = true; }
        };
        send.Click += async (_, _) => await GuardAsync(Send);
        roomTimer.Tick += async (_, _) => await GuardAsync(Poll);
        var chatKey = new KeyboardAccelerator { Key = VirtualKey.Enter, Modifiers = VirtualKeyModifiers.Control };
        chatKey.Invoked += async (_, args) =>
        {
            if (chat.Visibility != Visibility.Visible) return;
            args.Handled = true;
            await GuardAsync(stage == "idle" ? Start : Send);
        };
        chat.KeyboardAccelerators.Add(chatKey);
        var findKey = new KeyboardAccelerator { Key = VirtualKey.F, Modifiers = VirtualKeyModifiers.Control };
        findKey.Invoked += (_, args) =>
        {
            if (stage == "idle" || chat.Visibility != Visibility.Visible) return;
            args.Handled = true;
            find.Focus(FocusState.Keyboard);
            find.SelectAll();
        };
        chat.KeyboardAccelerators.Add(findKey);

        var latest = ActionButton("Latest", () => { ShowLatest(); return Task.CompletedTask; });
        ToolTipService.SetToolTip(latest, "Clear both filters and jump to the latest message");
        var top = ChatStack(ChatWithActions(roomTitle, RustyUi.Toolbar(RoomPage("Room details", 1), stop)),
            roomNote, stateProgress, compactRoster, RustyUi.Pair(Row(mineOnly, find, latest), historyNote, 670, 2.3));
        top.Spacing = 5;
        var body = new Grid();
        body.ColumnDefinitions.Add(new ColumnDefinition());
        body.ColumnDefinitions.Add(peopleColumn);
        sidebar.Margin = new Thickness(12, 0, 0, 0);
        Grid.SetColumn(sidebar, 1);
        body.Children.Add(timeline);
        body.Children.Add(sidebar);
        send.VerticalAlignment = VerticalAlignment.Bottom;
        var composer = ChatStack(parkedActions, ChatWithActions(draft, send),
            ChatWithActions(sendNote, RustyUi.Toolbar(copyDraft, retry)), retainDraft);
        composer.Spacing = 5;
        var surface = new Grid { RowSpacing = 10 };
        surface.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        surface.RowDefinitions.Add(new RowDefinition());
        surface.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        Grid.SetRow(body, 1);
        Grid.SetRow(composer, 2);
        surface.Children.Add(top);
        surface.Children.Add(body);
        surface.Children.Add(composer);
        conversation.Content = surface;
        // Keep the composer docked; only the shortest windows need an outer scrollbar.
        void FitChat(object sender, SizeChangedEventArgs args) =>
            surface.Height = Math.Max(conversation.ActualHeight, top.ActualHeight + composer.ActualHeight + 165);
        conversation.SizeChanged += FitChat;
        top.SizeChanged += FitChat;
        composer.SizeChanged += FitChat;
        chat.Children.Add(setup);
        chat.Children.Add(conversation);
        AddPage("Chat", "\uE8BD", chat);
        AddPage("Room details", "\uE716", detailsScroll);
        AddPage("Guide", "\uE897", new ScrollViewer
        {
            Content = RustyUi.Tiles(new[]
            {
                Card(ChatStack(Heading("Host or join"),
                    ChatText("Enter a distinct display name and an exact private IPv4 address. Hosts enter this PC’s address; guests enter the host’s address and a private invitation. Ctrl+Enter asks to connect."),
                    ChatText("If joining fails, check that the host is still listening on TCP 47381, that the room isn’t full and that your name is available. Edit setup to try again. There is no automatic retry."),
                    RoomPage("Go to chat", 0))),
                Card(ChatStack(Heading("Read and write"),
                    ChatText("Use Ctrl+F to search this window’s recent messages and names. Latest clears filters. Right-click a message to copy it. Enter inserts a new line; Ctrl+Enter sends."),
                    ChatText("A confirmed message was accepted by the room, not necessarily read. An unconfirmed message may have arrived. Copy a draft, or keep it in this window with Edit setup and explicitly restore it after checking the new room."))),
                Card(ChatStack(Heading("Before you share"),
                    ChatText("People can join while the host’s invitation is valid. Check Room details. Anyone in the room may keep a copy, and hosts see all messages. Stop the room to revoke its invitation."),
                    RoomPage("Room details", 1)))
            }, 275, 3)
        });
    }
}
