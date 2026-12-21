({
    // Built into the Allcords engine by tools/build_nightcord.py (inserted in the
    // plugin registry). The official Allcords account: a local, read-only DM pinned
    // at the top of the DM list. Nothing here is sent to Discord.
    name: "AllcordsOfficial",
    description: "The official Allcords account: a local DM with the welcome guide. Nothing is sent to Discord.",
    authors: [{ name: "Solo", id: 0n }],
    required: true,
    startAt: "WebpackReady",
    dependencies: ["MessageEventsAPI"],

    BOT: "1577111991091200001",
    CHANNEL: "1577111991091200002",
    MESSAGE: "1581098257612800003",
    LOGO: "{{png:allcords-logo-64.png}}",
    SEEN: "allcords_official_opened_v1",
    BIO: "Official Allcords account. Welcome guide and news, stored on your PC only.",
    INVITE: "alcds",
    // The community lives on Telegram: the invite in the official DM points there.
    TELEGRAM: "https://t.me/+wRZcFHpAMzJhNjc0",
    GUILD: "1570916001107673289",
    JOIN_ASKED: "allcords_join_prompt_v1",
    // Accounts that already had Allcords Plugins on get the invite as a local
    // message in this DM instead of the card (stored time of that message).
    JOIN_DM: "allcords_join_dm_v1",

    CONTENT: [
        "# Welcome to Allcords",
        "Allcords is your multi-account Discord client: up to **30 profiles**, each with its own session, one click apart (**Ctrl + Shift + K** to switch).",
        "",
        "**Allcords Plugins are now on for this account.** Every plugin starts **off** except **Saved Messages**, so nothing changes until you choose.",
        "",
        "## Where to start",
        "- **User Settings → Allcords → Plugins**: hundreds of plugins. Turn on only what you want.",
        "- **Themes**: apply a theme or write your own QuickCSS.",
        "- **Saved Messages**: a private DM in your list. Notes and media stay on your PC.",
        "- **User Plugins**: drop a `.js` file into `%LOCALAPPDATA%\\Allcords\\plugins` (**Vérifier** / **Open Folder** buttons).",
        "",
        "## Good to know",
        "- Plugins run locally, for this account only. Your other profiles are not affected.",
        "- Some plugins use outside services (AI, uploads, translation): read their description before turning them on.",
        "- Modified clients go against Discord's Terms of Service. Use at your own risk.",
        "",
        "Made by **Solo** (@y04i)."
    ].join("\n"),

    patches: [
        {
            find: '"dm-quick-launcher"===',
            replacement: {
                match: /privateChannelIds:([^,]+)(?=,listRef:)/,
                replace: "privateChannelIds:$self.injectDm($1)"
            }
        }
    ],

    injectDm(ids) {
        if (!Array.isArray(ids)) return ids;
        return [this.CHANNEL, ...ids.filter(id => id !== this.CHANNEL)];
    },

    // --- Records ------------------------------------------------------------------

    user() {
        if (this._user) return this._user;
        const self = this;
        const raw = {
            id: this.BOT, username: "allcords", discriminator: "0000",
            globalName: "Allcords", global_name: "Allcords", avatar: "allcords",
            bot: true, system: false, verified: true,
            // Verified app + verified bot developer.
            public_flags: (1 << 16) | (1 << 17), publicFlags: (1 << 16) | (1 << 17), flags: (1 << 16) | (1 << 17)
        };
        try {
            const User = Vencord.Webpack.Common.UserStore.getCurrentUser()?.constructor;
            if (User) {
                const u = new User(raw);
                u.isVerifiedBot = () => true;
                u.isBot = () => true;
                u.isSystemUser = () => false;
                u.isOfficialSystem = () => false;
                u.getAvatarURL = () => self.LOGO;
                u.getAvatarSource = () => ({ uri: self.LOGO });
                u.getBannerURL = () => null;
                u.getAvatarDecorationURL = () => null;
                u.hasUniqueUsername = () => true;
                this._user = u;
                return u;
            }
        } catch (e) { }
        return { ...raw, getAvatarURL: () => self.LOGO, isVerifiedBot: () => true, isBot: () => true, hasUniqueUsername: () => true, toString: () => `<@${self.BOT}>` };
    },

    channel() {
        if (this._channel) return this._channel;
        const user = this.user();
        const raw = { id: this.CHANNEL, type: 1, recipients: [user], rawRecipients: [user], last_message_id: this.joinDmTime() ? this.joinDmId(this.joinDmTime()) : this.MESSAGE, is_spam: false, is_message_request: false };
        try {
            const create = Vencord.Webpack.findByCode(".GUILD_TEXT]", "fromServer)");
            const c = create && create(raw);
            if (c) {
                c.isSystemDM = () => false;
                c.isDM = () => true;
                c.isPrivate = () => true;
                c.getRecipientId = () => this.BOT;
                this._channel = c;
                return c;
            }
        } catch (e) { }
        return raw;
    },

    joinDmTime() {
        try { const t = Number(this.store().getItem(this.JOIN_DM)); return t > 0 ? t : 0; } catch (e) { return 0; }
    },

    joinDmId(t) {
        return String((BigInt(t) - 1420070400000n) << 22n);
    },

    joinDmRaw(t) {
        let me = null;
        try { me = Vencord.Webpack.Common.UserStore.getCurrentUser(); } catch (e) { }
        const mention = me ? `<@${me.id}> ` : "";
        const content = `${mention}**Join the Allcords community on Telegram!**\nSupport, news, updates and plugin ideas: ${this.TELEGRAM}`;
        return {
            id: this.joinDmId(t), channel_id: this.CHANNEL,
            author: { id: this.BOT, username: "allcords", discriminator: "0000", global_name: "Allcords", avatar: "allcords", bot: true, public_flags: (1 << 16) | (1 << 17) },
            content, timestamp: new Date(t).toISOString(), edited_timestamp: null,
            tts: false, mention_everyone: false,
            mentions: me ? [{ id: me.id, username: me.username, discriminator: me.discriminator || "0", global_name: me.globalName ?? null, avatar: me.avatar ?? null }] : [],
            mention_roles: [], attachments: [], embeds: [], pinned: false, type: 0, flags: 0
        };
    },

    // Once per account that already had Allcords Plugins on: the invite arrives as a
    // new message in the official DM and mentions the person. It stays on this PC.
    pingServer() {
        try {
            if (this.store().getItem(this.JOIN_ASKED) || this.joinDmTime() || this.inServer()) return;
            const t = Date.now();
            this.store().setItem(this.JOIN_DM, String(t));
            this._channel = null;
            const raw = this.joinDmRaw(t);
            this.refresh();
            Vencord.Webpack.Common.FluxDispatcher.dispatch({ type: "MESSAGE_CREATE", channelId: this.CHANNEL, message: raw, optimistic: false, isPushNotification: false });
        } catch (e) { }
    },

    messages() {
        const raw = {
            id: this.MESSAGE, channel_id: this.CHANNEL,
            author: { id: this.BOT, username: "allcords", discriminator: "0000", global_name: "Allcords", avatar: "allcords", bot: true, public_flags: (1 << 16) | (1 << 17) },
            content: this.CONTENT, timestamp: "2026-12-12T00:00:00.000Z", edited_timestamp: null,
            tts: false, mention_everyone: false, mentions: [], mention_roles: [], attachments: [], embeds: [],
            pinned: false, type: 0, flags: 0
        };
        const list = [raw];
        const t = this.joinDmTime();
        if (t) list.unshift(this.joinDmRaw(t));
        try {
            const create = Vencord.Webpack.findByCode(".createFromServer(", ".isBlockedForMessage", "messageReference:");
            if (create) return list.map(m => create(m));
        } catch (e) { }
        return list;
    },

    // --- Showing the DM -------------------------------------------------------------

    refresh() {
        const { FluxDispatcher } = Vencord.Webpack.Common;
        try { FluxDispatcher.dispatch({ type: "CHANNEL_CREATE", channel: this.channel() }); } catch (e) { }
        for (const name of ["ChannelStore", "PrivateChannelSortStore", "UserStore"]) {
            try { Vencord.Webpack.findStore(name)?.emitChange(); } catch (e) { }
        }
    },

    load() {
        const { FluxDispatcher } = Vencord.Webpack.Common;
        this.refresh();
        try {
            FluxDispatcher.dispatch({
                type: "LOAD_MESSAGES_SUCCESS", channelId: this.CHANNEL, messages: this.messages(),
                isBefore: false, isAfter: false, hasMoreBefore: false, hasMoreAfter: false, limit: 50
            });
        } catch (e) { }
    },

    onBeforeMessageSend(channelId) {
        if (channelId !== this.CHANNEL) return;
        try {
            const { Toasts } = Vencord.Webpack.Common;
            Toasts.show({ message: "This is the official Allcords account: it can't receive messages.", type: Toasts.Type.MESSAGE, id: Toasts.genId() });
        } catch (e) { }
        return { cancel: true };
    },

    flux: {
        CONNECTION_OPEN() { Vencord.Plugins.plugins.AllcordsOfficial.ready(); },
        POST_CONNECTION_OPEN() { Vencord.Plugins.plugins.AllcordsOfficial.refresh(); },
        CONNECTION_RESUMED() { Vencord.Plugins.plugins.AllcordsOfficial.refresh(); },
        CHANNEL_SELECT(event) {
            const self = Vencord.Plugins.plugins.AllcordsOfficial;
            if (event?.channelId === self.CHANNEL) setTimeout(() => self.load(), 0);
        }
    },

    // First time on this account: open the official DM once.
    ready() {
        this.refresh();
        setTimeout(() => this.refresh(), 500);
        clearTimeout(this._offer);
        let known = false;
        try { known = !!this.store().getItem(this.SEEN); } catch (e) { }
        this._offer = setTimeout(() => { if (known) this.pingServer(); this.offerServer(); }, 6000);
        try {
            if (known) return;
            this.store().setItem(this.SEEN, String(Date.now()));
            setTimeout(() => {
                try { Vencord.Webpack.Common.NavigationRouter.transitionTo(`/channels/@me/${this.CHANNEL}`); } catch (e) { }
            }, 1500);
        } catch (e) { }
    },

    // --- Allcords server -------------------------------------------------------------
    // The person joins through Discord's own invite window and confirms there:
    // nothing joins a server on its own.

    inServer() {
        try { return !!Vencord.Webpack.Common.GuildStore.getGuild(this.GUILD); } catch (e) { return false; }
    },

    API: "https://allcords.com/api/join",

    // Discord removes window.localStorage once it has loaded; the engine keeps a copy.
    store() {
        return Vencord.Util?.localStorage || window.localStorage;
    },

    // One line in Allcords' local log (stream.log), to follow the invite steps.
    log(line) {
        try { window.chrome?.webview?.postMessage({ type: "allcords-log", line: String(line) }); } catch (e) { }
    },

    toast(message, failure) {
        try {
            const { Toasts } = Vencord.Webpack.Common;
            Toasts.show({ message, type: failure ? Toasts.Type.FAILURE : Toasts.Type.SUCCESS, id: Toasts.genId() });
        } catch (e) { }
    },

    openInvite() {
        try { Vencord.Util.openInviteModal(this.INVITE).catch(() => window.open("https://discord.gg/" + this.INVITE, "_blank")); }
        catch (e) { window.open("https://discord.gg/" + this.INVITE, "_blank"); }
    },

    // Discord's own "Authorize" window for the Allcords bot. Only if the person clicks
    // Authorize does the bot add them to the Allcords server (allcords.com/api/join,
    // which keeps nothing). If that service is off, the usual invite window opens.
    async joinServer() {
        try { this.store().setItem(this.JOIN_ASKED, "joined"); } catch (e) { }
        let config = null;
        try {
            const r = await fetch(this.API + "/config", { cache: "no-store" });
            if (r.ok) config = await r.json();
        } catch (e) { this.log("join: config unreachable " + e); }
        const { OAuth2AuthorizeModal, React, NavigationRouter } = Vencord.Webpack.Common;
        this.log(`join: config ${config?.clientId ? "ok" : "missing"}, modal ${!!OAuth2AuthorizeModal}, openModal ${!!Vencord.Util.openModal}`);
        if (!config?.clientId || !OAuth2AuthorizeModal || !Vencord.Util.openModal) return this.openInvite();
        Vencord.Util.openModal(props => React.createElement(OAuth2AuthorizeModal, {
            ...props,
            scopes: config.scopes,
            responseType: "code",
            redirectUri: config.redirectUri,
            permissions: 0n,
            clientId: config.clientId,
            cancelCompletesFlow: false,
            callback: async ({ location }) => {
                try {
                    const code = new URL(location).searchParams.get("code");
                    if (!code) return;
                    const r = await fetch(this.API, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ code }) });
                    const res = await r.json().catch(() => ({}));
                    if (!r.ok || !res.ok) throw new Error(res.error || r.status);
                    this.toast(res.joined ? "Welcome to the Allcords server!" : "You're already in the Allcords server.");
                    setTimeout(() => { try { NavigationRouter.transitionToGuild(this.GUILD); } catch (e) { } }, 800);
                } catch (e) {
                    this.log("join: failed " + e);
                    this.toast("Couldn't join automatically, opening the invite.", true);
                    this.openInvite();
                }
            }
        }));
    },

    // Once per account, when Allcords Plugins are on: Discord's "Authorize Nolive" window
    // opens by itself. The person joins only if they click Authorize; closing it
    // means "no" and it never comes back on this account.
    offerServer() {
        try {
            this.log(`join: check asked=${this.store().getItem(this.JOIN_ASKED)} inServer=${this.inServer()}`);
            if (this.store().getItem(this.JOIN_ASKED) || this.inServer()) return;
        } catch (e) { return; }
        this.joinServer();
    },

    // --- Store hooks (restored on stop) ------------------------------------------

    wrap(target, key, make) {
        if (!target || typeof target[key] !== "function") return;
        const original = target[key];
        target[key] = make(original);
        (this._undo ||= []).push(() => { target[key] = original; });
    },

    start() {
        const self = this;
        const { UserStore, ChannelStore } = Vencord.Webpack.Common;
        const CH = this.CHANNEL, BOT = this.BOT;
        const idOf = v => typeof v === "string" ? v : v?.id ?? v?.channelId ?? v?.userId;
        const withDm = list => {
            if (!Array.isArray(list)) return list;
            const rest = list.filter(v => idOf(v) !== CH);
            return [typeof list[0] === "string" || !list.length ? CH : self.channel(), ...rest];
        };

        // Joining a server by invite: when Discord refuses, the reason goes to the local log
        // (status, Discord's error code, whether a captcha was asked). Nothing else is kept.
        this.wrap(Vencord.Webpack.Common.RestAPI, "post", f => function (opts) {
            const result = f.apply(this, arguments);
            const url = String(opts?.url ?? "");
            const invite = /^\/invites\/([\w-]{1,40})$/.exec(url)?.[1];
            if (invite && result?.then) result.then(
                () => self.log(`invite: ${invite} accepted`),
                e => {
                    const b = e?.body || {};
                    self.log(`invite: ${invite} refused status=${e?.status ?? "?"} code=${b.code ?? "-"} captcha=${b.captcha_key || b.captcha_sitekey ? "yes" : "no"} ${String(b.message || e?.message || "").slice(0, 80)}`);
                });
            return result;
        });
        this.wrap(UserStore, "getUser", f => function (id) { return id === BOT ? self.user() : f.apply(this, arguments); });
        this.wrap(UserStore, "getUsers", f => function () { return { ...(f.apply(this, arguments) || {}), [BOT]: self.user() }; });

        this.wrap(ChannelStore, "getChannel", f => function (id) { return id === CH ? self.channel() : f.apply(this, arguments); });
        this.wrap(ChannelStore, "getBasicChannel", f => function (id) { return id === CH ? self.channel() : f.apply(this, arguments); });
        this.wrap(ChannelStore, "hasChannel", f => function (id) { return id === CH || f.apply(this, arguments); });
        this.wrap(ChannelStore, "getPrivateChannels", f => function () { return { ...(f.apply(this, arguments) || {}), [CH]: self.channel() }; });
        this.wrap(ChannelStore, "getMutablePrivateChannels", f => function () { return { ...(f.apply(this, arguments) || {}), [CH]: self.channel() }; });
        this.wrap(ChannelStore, "getSortedPrivateChannels", f => function () { return withDm(f.apply(this, arguments) || []); });
        this.wrap(ChannelStore, "getDMFromUserId", f => function (id) { return id === BOT ? CH : f.apply(this, arguments); });
        this.wrap(ChannelStore, "getDMChannelFromUserId", f => function (id) { return id === BOT ? self.channel() : f.apply(this, arguments); });
        this.wrap(ChannelStore, "getDMUserIds", f => function () { const r = f.apply(this, arguments) || []; return Array.isArray(r) && !r.includes(BOT) ? [BOT, ...r] : r; });
        this.wrap(ChannelStore, "getMutableDMsByUserIds", f => function () { return { ...(f.apply(this, arguments) || {}), [BOT]: CH }; });

        const sort = Vencord.Webpack.findStore("PrivateChannelSortStore");
        for (const key of ["getPrivateChannelIds", "getSortedPrivateChannelIds", "getSortedPrivateChannels"])
            this.wrap(sort, key, f => function () { return withDm(f.apply(this, arguments)); });

        try {
            const avatars = Vencord.Webpack.findByProps("getUserAvatarURL");
            this.wrap(avatars, "getUserAvatarURL", f => function (user) { return idOf(user) === BOT ? self.LOGO : f.apply(this, arguments); });
        } catch (e) { }

        try {
            const relations = Vencord.Webpack.findStore("RelationshipStore");
            this.wrap(relations, "isBlocked", f => function (id) { return id === BOT ? false : f.apply(this, arguments); });
        } catch (e) { }

        try {
            const profiles = Vencord.Webpack.findStore("UserProfileStore");
            const since = new Date("2026-12-01T00:00:00.000Z");
            this.wrap(profiles, "getUserProfile", f => function (id) {
                if (id !== BOT) return f.apply(this, arguments);
                return { user: self.user(), bio: self.BIO, connectedAccounts: [], premiumSince: null, premiumType: null, accentColor: 0, banner: null, themeColors: null, profileSince: since, badges: [] };
            });
            this.wrap(profiles, "isFetchingProfile", f => function (id) { return id === BOT ? false : f.apply(this, arguments); });
            this.wrap(profiles, "getUserProfileFetchStatus", f => function (id) { return id === BOT ? "SUCCESS" : f.apply(this, arguments); });
        } catch (e) { }

        try {
            const actions = Vencord.Webpack.findByProps("fetchMessages", "deleteMessage");
            this.wrap(actions, "fetchMessages", f => function (args) { return args?.channelId === CH ? (self.load(), Promise.resolve()) : f.apply(this, arguments); });
            this.wrap(actions, "deleteMessage", f => function (channelId) { return channelId === CH ? Promise.resolve() : f.apply(this, arguments); });
        } catch (e) { }

        // Nothing about this DM ever reaches Discord's API.
        try {
            const rest = Vencord.Webpack.findByProps("get", "post", "put", "del");
            const fake = body => {
                const p = Promise.resolve({ ok: true, status: 200, body, text: JSON.stringify(body), headers: {} });
                for (const m of ["query", "send", "set", "type", "accept", "timeout", "retry", "redirects", "on", "ok", "end"])
                    p[m] = cb => { if (m === "end" && typeof cb === "function") try { cb(null, { ok: true, status: 200, body }); } catch (e) { } return p; };
                return p;
            };
            const ours = req => { const url = typeof req === "string" ? req : req?.url; return !!url && (url.includes(CH) || url.includes(BOT)); };
            this.wrap(rest, "get", f => function (req) {
                if (!ours(req)) return f.apply(this, arguments);
                const url = typeof req === "string" ? req : req.url;
                if (url.includes("messages")) return fake([]);
                if (url.includes("profile")) return fake({ user: { id: BOT, username: "allcords", global_name: "Allcords", bot: true }, user_profile: { bio: self.BIO }, connected_accounts: [], mutual_guilds: [], badges: [] });
                return fake({});
            });
            for (const key of ["post", "put", "patch", "del", "delete"])
                this.wrap(rest, key, f => function (req) { return ours(req) ? fake({}) : f.apply(this, arguments); });
        } catch (e) { }

        this.refresh();
        setTimeout(() => this.refresh(), 300);
        setTimeout(() => this.refresh(), 1500);
        try { if (Vencord.Webpack.Common.UserStore.getCurrentUser()) this.ready(); } catch (e) { }
        try { if (Vencord.Webpack.Common.SelectedChannelStore.getChannelId() === CH) this.load(); } catch (e) { }
    },

    stop() {
        clearTimeout(this._offer);
        (this._undo || []).forEach(undo => { try { undo(); } catch (e) { } });
        this._undo = [];
    }
})
