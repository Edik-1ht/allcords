({
    // Built into the Allcords engine by tools/build_nightcord.py: the BigFileUpload plugin
    // expects helpers from the Discord desktop app, which the web build does not have.
    // These do the same uploads from the page itself (the hosts accept requests from
    // discord.com, and Allcords allows them in Discord's content policy).

    // One line in Allcords' local log (stream.log).
    log(line) {
        try { window.chrome?.webview?.postMessage({ type: "allcords-log", line: "BigFileUpload: " + String(line) }); } catch (e) { }
    },

    // Runs one upload and logs how it went, so a failure can be traced.
    async traced(service, run) {
        try {
            const result = await run();
            this.log(`${service} ${typeof result === "string" ? result.slice(0, 80) : JSON.stringify(result).slice(0, 120)}`);
            return result;
        } catch (e) {
            this.log(`${service} failed: ${e && (e.stack || e.message) || e}`.slice(0, 190));
            throw e;
        }
    },

    form(fields, fileField, buffer, name, type) {
        const form = new FormData();
        for (const [key, value] of Object.entries(fields || {})) {
            if (value !== undefined && value !== null && value !== "") form.append(key, String(value));
        }
        form.append(fileField, new Blob([buffer], { type: type || "application/octet-stream" }), name || "file");
        return form;
    },

    async uploadFileToGofileNative(url, buffer, name, type, token) {
        return this.traced("gofile", async () => {
            // GoFile's current upload address (the older per-server addresses still redirect here).
            const response = await fetch("https://upload.gofile.io/uploadfile", {
                method: "POST",
                body: this.form({ token: (token || "").trim() }, "file", buffer, name, type)
            });
            const result = await response.json();
            if (result?.status === "ok" && result.data && !result.data.downloadPage && result.data.code) {
                result.data.downloadPage = `https://gofile.io/d/${result.data.code}`;
            }
            return result;
        });
    },

    async uploadFileToLitterboxNative(buffer, name, type, time) {
        return this.traced("litterbox", async () => {
            const response = await fetch("https://litterbox.catbox.moe/resources/internals/api.php", {
                method: "POST",
                body: this.form({ reqtype: "fileupload", time: time || "72h" }, "fileToUpload", buffer, name, type)
            });
            return (await response.text()).trim();
        });
    },

    async uploadFileToCatboxNative(url, buffer, name, type, userHash) {
        return this.traced("catbox", async () => {
            try {
                const response = await fetch(url || "https://catbox.moe/user/api.php", {
                    method: "POST",
                    body: this.form({ reqtype: "fileupload", userhash: (userHash || "").trim() }, "fileToUpload", buffer, name, type)
                });
                return (await response.text()).trim();
            } catch (e) {
                // Catbox does not answer requests made from a web page.
                try {
                    const { Toasts } = Vencord.Webpack.Common;
                    Toasts.show({ message: "Catbox refuses uploads from Discord web: choose GoFile or Litterbox in BigFileUpload's settings.", type: Toasts.Type.FAILURE, id: Toasts.genId() });
                } catch (e2) { }
                throw e;
            }
        });
    },

    async uploadFileCustomNative(url, buffer, name, type, fileField, args, headers, responseType, urlPath) {
        return this.traced("custom", async () => {
            const response = await fetch(url, {
                method: "POST",
                headers: headers || {},
                body: this.form(args, fileField || "file[]", buffer, name, type)
            });
            if (responseType !== "JSON") return (await response.text()).trim();
            let value = await response.json();
            for (const key of urlPath || []) value = value?.[key];
            return typeof value === "string" ? value : "";
        });
    }
})
