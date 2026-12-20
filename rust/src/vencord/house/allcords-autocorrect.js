// Plugin maison Allcords — activé par défaut.
// Corrige l'orthographe et la grammaire du message juste avant son envoi.
// La clé Groq est celle que tu as déjà saisie dans Paramètres → AllcordsAI.
// Bouton « Aa » dans la barre de message, ou Ctrl+Alt+A, pour l'allumer ou l'éteindre.
// Ce qu'il fait est écrit dans %LOCALAPPDATA%\Allcords\plugin.log.
// Pour le désactiver complètement : renommez-le en « allcords-autocorrect.disabled.js ».
Allcords.definePlugin({
  name: "Allcords — AutoCorrect",
  description: "Corrige l'orthographe avant l'envoi. Bouton « Aa » dans la barre de message, ou Ctrl+Alt+A.",
  start(api) {
    var V = window.Vencord;
    if (!V || !V.Api) {
      api.log("AutoCorrect : moteur de mods indisponible, plugin inactif.");
      return;
    }

    // Les noms internes du moteur changent à chaque version : on cherche le
    // module par ce qu'il sait faire, pas par son nom.
    function moduleWith(method) {
      var modules = V.Api || {};
      for (var k in modules) {
        try {
          if (modules[k] && typeof modules[k][method] === "function") return modules[k];
        } catch (e) {}
      }
      return null;
    }

    var events = moduleWith("addMessagePreSendListener");
    if (!events) {
      api.log("AutoCorrect : le moteur n'expose pas l'envoi de message, plugin inactif.");
      return;
    }

    var STORE = "allcords-autocorrect-on";
    var KEY = "groq-shared-api-key";
    var URL = "https://api.groq.com/openai/v1/chat/completions";
    // Essayés dans l'ordre : si l'un n'est pas disponible sur la clé, on passe au
    // suivant, et celui qui a marché passe en tête pour les messages suivants.
    var MODELS = ["openai/gpt-oss-120b", "llama-3.3-70b-versatile", "llama-3.1-8b-instant"];
    var PROMPT = [
      "Tu es un correcteur orthographique. Corrige les fautes d'orthographe, de grammaire,",
      "d'accord, de conjugaison et de ponctuation du texte de l'utilisateur.",
      "Réponds UNIQUEMENT avec le texte corrigé : pas de guillemets, pas d'explication, pas de préambule.",
      "Garde exactement la même langue, le même sens, le même ton et le même niveau de langage.",
      "Ne touche pas aux emojis, aux mentions (@...), aux salons (#...), aux liens, aux émoticônes",
      "personnalisées (:nom:) ni à la mise en forme Markdown.",
      "N'ajoute aucune information et n'en retire aucune.",
      "Si le texte est déjà correct, renvoie-le tel quel.",
    ].join(" ");

    // Discord retire localStorage de sa page : l'état vit dans le magasin du moteur.
    var on = true; // allumé par défaut
    var redraws = new Set();
    var gone = {}; // modèles que Groq ne connaît plus sur cette clé

    function store() {
      var candidates = [V.Api && V.Api.DataStore, V.DataStore];
      for (var i = 0; i < candidates.length; i++) {
        var one = candidates[i];
        if (one && typeof one.get === "function" && typeof one.set === "function") return one;
      }
      return null;
    }

    function redraw() {
      redraws.forEach(function (f) {
        try {
          f();
        } catch (e) {}
      });
    }

    (async function () {
      try {
        var kept = store() && (await store().get(STORE));
        if (kept === false || kept === "0") {
          on = false;
          redraw();
        }
      } catch (e) {}
    })();

    function toast(text, bad) {
      try {
        var T = V.Webpack && V.Webpack.Common && V.Webpack.Common.Toasts;
        if (T && T.show && T.create) {
          T.show(T.create(text, bad ? T.Type.FAILURE : T.Type.MESSAGE));
        }
      } catch (e) {}
    }

    function toggle() {
      on = !on;
      try {
        if (store()) store().set(STORE, on);
      } catch (e) {}
      redraw();
      toast(on ? "AutoCorrect activé" : "AutoCorrect désactivé");
    }

    async function apiKey() {
      var shop = store();
      try {
        var value = shop && (await shop.get(KEY));
        if (typeof value === "string" && value.trim()) return value.trim();
      } catch (e) {}
      return "";
    }

    // Discord refuse api.groq.com dans la page (Content-Security-Policy), donc
    // Allcords poste la requête à notre place, comme pour la traduction.
    var bridge = (function () {
      var w = window.chrome && window.chrome.webview;
      if (!w) return null;
      var n = 0;
      var waiting = {};
      w.addEventListener("message", function (e) {
        var d = e.data;
        if (d && d.type === "ai-fetch" && waiting[d.nonce]) {
          waiting[d.nonce](d);
          delete waiting[d.nonce];
        }
      });
      return function (key, body) {
        return new Promise(function (ok, ko) {
          var k = ++n;
          waiting[k] = function (d) {
            if (d.error) ko(new Error(d.error));
            else ok({ status: d.status || 0, body: d.body || "" });
          };
          w.postMessage({ type: "ai-fetch", nonce: k, url: URL, key: key, body: body });
          setTimeout(function () {
            if (waiting[k]) {
              delete waiting[k];
              ko(new Error("Allcords n'a pas répondu"));
            }
          }, 25000);
        });
      };
    })();

    // Le même appel : par le pont natif quand il existe, sinon directement.
    async function ask(key, body) {
      if (bridge) return bridge(key, body);
      var answer = await fetch(URL, {
        method: "POST",
        headers: { "Content-Type": "application/json", Authorization: "Bearer " + key },
        body: body,
      });
      return { status: answer.status, body: await answer.text() };
    }

    // Le modèle aime encadrer sa réponse : on enlève ce qu'il a ajouté autour.
    function clean(text, original) {
      var out = String(text).trim();
      if (out.indexOf("```") === 0 && out.lastIndexOf("```") === out.length - 3) {
        out = out.replace(/^```[a-zA-Z]*\r?\n?/, "").replace(/\r?\n?```$/, "").trim();
      }
      out = out.replace(/^(?:voici (?:le )?(?:texte )?corrig[ée]?|texte corrig[ée]|correction|corrected text|output|result)\s*:\s*/i, "").trim();
      var pairs = [['"', '"'], ["«", "»"], ["“", "”"], ["'", "'"]];
      for (var i = 0; i < pairs.length; i++) {
        var a = pairs[i][0], b = pairs[i][1];
        if (out.length > 1 && out.indexOf(a) === 0 && out.lastIndexOf(b) === out.length - b.length && original.indexOf(a) !== 0) {
          out = out.slice(a.length, out.length - b.length).trim();
        }
      }
      return out;
    }

    async function correct(text) {
      var key = await apiKey();
      if (!key) {
        api.log("AutoCorrect : aucune cle Groq enregistree");
        toast("AutoCorrect : aucune clé Groq. Paramètres → AllcordsAI.", true);
        return null;
      }
      var problem = "aucun modèle n'a répondu";
      for (var i = 0; i < MODELS.length; i++) {
        var model = MODELS[i];
        if (gone[model]) continue;
        try {
          var answer = await ask(
            key,
            JSON.stringify({
              model: model,
              temperature: 0,
              max_tokens: 1024,
              messages: [
                { role: "system", content: PROMPT },
                { role: "user", content: text },
              ],
            })
          );
          if (answer.status !== 200) {
            if (answer.status === 401) {
              problem = "clé Groq refusée (401)";
              break;
            }
            if (answer.status === 429) {
              problem = "limite Groq atteinte, réessaie dans un instant";
              break;
            }
            problem = "Groq " + answer.status + " (" + model + ")";
            api.log("AutoCorrect : " + problem);
            // 404 : le modèle n'existe plus sur cette clé, inutile de le redemander.
            if (answer.status === 404) gone[model] = true;
            continue; // modèle indisponible : on tente le suivant
          }
          var data = JSON.parse(answer.body);
          var out = data && data.choices && data.choices[0] && data.choices[0].message && data.choices[0].message.content;
          if (typeof out !== "string" || !out.trim()) {
            problem = "réponse vide du modèle";
            continue;
          }
          out = clean(out, text);
          if (!out) {
            problem = "réponse vide du modèle";
            continue;
          }
          if (out.length > text.length * 3) {
            problem = "réponse hors sujet, message laissé tel quel";
            break;
          }
          // Celui-là répond : on commence par lui la prochaine fois.
          if (MODELS[0] !== model) {
            MODELS.splice(MODELS.indexOf(model), 1);
            MODELS.unshift(model);
          }
          return out;
        } catch (e) {
          problem = String((e && e.message) || e);
          api.log("AutoCorrect : " + model + " -> " + problem);
        }
      }
      api.log("AutoCorrect : echec - " + problem);
      toast("AutoCorrect : " + problem, true);
      return null;
    }

    // Trop court, commande, lien seul ou bloc de code : on n'y touche pas.
    function skip(text) {
      var t = text.trim();
      return t.length < 3 || /^[/!+.?$%^&*~>;-]/.test(t) || /^https?:\/\/\S+$/i.test(t) || (t.indexOf("```") === 0 && t.lastIndexOf("```") === t.length - 3);
    }

    events.addMessagePreSendListener(async function (channelId, message) {
      try {
        if (!on || !message || typeof message.content !== "string") return;
        if (skip(message.content)) return;
        var fixed = await correct(message.content);
        if (fixed && fixed !== message.content) {
          message.content = fixed;
          api.log("AutoCorrect : message corrige");
        }
      } catch (e) {
        api.log("AutoCorrect : " + ((e && e.message) || e));
        toast("AutoCorrect : " + ((e && e.message) || e), true);
      }
    });

    // Le bouton « Aa » dans la barre de message, quand le moteur le permet.
    var buttons = moduleWith("addChatBarButton");
    var React = V.Webpack && V.Webpack.Common && V.Webpack.Common.React;
    if (buttons && buttons.ChatBarButton && React) {
      var Button = function (props) {
        var where = props && props.type && props.type.analyticsName;
        if (where && where !== "normal" && where !== "sidebar") return null;
        var again = React.useReducer(function (x) {
          return x + 1;
        }, 0)[1];
        React.useEffect(function () {
          redraws.add(again);
          return function () {
            redraws.delete(again);
          };
        }, []);
        return React.createElement(
          buttons.ChatBarButton,
          {
            tooltip: on ? "AutoCorrect activé — cliquez pour l'éteindre" : "AutoCorrect éteint — cliquez pour l'allumer",
            onClick: toggle,
          },
          React.createElement(
            "svg",
            { width: 20, height: 20, viewBox: "0 0 24 24", style: { opacity: on ? 1 : 0.4 } },
            React.createElement(
              "text",
              { x: 12, y: 16, textAnchor: "middle", fontSize: 13, fontWeight: 700, fill: "currentColor" },
              "Aa"
            ),
            on
              ? React.createElement("rect", { x: 4, y: 18.5, width: 16, height: 2, rx: 1, fill: "currentColor" })
              : null
          )
        );
      };
      try {
        buttons.addChatBarButton("allcords-autocorrect", Button);
      } catch (e) {
        api.log("AutoCorrect : bouton indisponible, " + ((e && e.message) || e));
      }
    }

    // Raccourci de secours, utile si le bouton ne s'affiche pas.
    window.addEventListener(
      "keydown",
      function (e) {
        if (e.ctrlKey && e.altKey && (e.key === "a" || e.key === "A")) {
          e.preventDefault();
          toggle();
        }
      },
      true
    );

    api.log("AutoCorrect pret, " + (bridge ? "par le pont Allcords" : "en direct") + ", " + (on ? "allume" : "eteint"));
  },
});
