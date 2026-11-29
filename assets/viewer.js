(function () {
    "use strict";

    const video = document.getElementById("screen");
    const panel = document.getElementById("panel");
    const status = document.getElementById("status");
    const form = document.getElementById("pair");
    const input = document.getElementById("code");
    const connect = document.getElementById("connect");
    const play = document.getElementById("play");
    const sound = document.getElementById("sound");
    const fullscreen = document.getElementById("fullscreen");
    const stopWatching = document.getElementById("stop-watching");
    const stage = document.querySelector("main");
    const requestFullscreen = stage.requestFullscreen || stage.webkitRequestFullscreen;
    const exitFullscreen = document.exitFullscreen || document.webkitExitFullscreen;
    const canFullscreen = typeof requestFullscreen === "function" && typeof exitFullscreen === "function";
    const autoConnect = document.body.dataset.autoConnect === "true";
    const language = /^ru(?:-|$)/i.test(navigator.language) ? "ru" : "en";
    const translations = {
        en: {
            screenLabel: "Screen stream",
            pinPrompt: "Enter the six-digit PIN shown in the sender’s terminal.",
            pinLabel: "Connection PIN",
            connect: "Connect",
            play: "Play",
            enableSound: "Enable sound",
            muteSound: "Mute sound",
            fullscreen: "Full screen",
            exitFullscreen: "Exit full screen",
            stopWatching: "Stop watching",
            viewingStopped: "You left the stream. Select Connect to watch again.",
            streamEnded: "This stream has ended. Select Connect to watch again.",
            wrongPin: "Incorrect PIN. Check the current PIN in the sender’s terminal.",
            unsupportedCodec: "This browser did not offer a compatible H.264 codec for WebRTC.",
            busy: "A connection is already in progress. Please try again.",
            tooManyAttempts: "Too many incorrect attempts. Wait 30 seconds and try again.",
            offerFailed: "Could not start playback. Check that ubcast is running on the sender.",
            playPrompt: "Select Play to start watching.",
            browserUnsupported: "This browser does not support WebRTC playback.",
            connecting: "Connecting to the sender…",
            noPicture: "Connected, but the browser could not show the video. Try running ubcast with --resolution 720p.",
            noNetwork: "No video received. Check the local network and make sure the UDP port is open.",
            disconnected: "The connection to the sender was lost. Connect again.",
            connectFailed: "Could not connect. Check the address and try again.",
            invalidAddress: "Could not read the PIN from the address. Enter it manually.",
            playFailed: "The browser could not play the video."
        },
        ru: {
            screenLabel: "Трансляция экрана",
            pinPrompt: "Введите шестизначный ПИН из терминала на компьютере.",
            pinLabel: "Код подключения",
            connect: "Подключить",
            play: "Воспроизвести",
            enableSound: "Включить звук",
            muteSound: "Выключить звук",
            fullscreen: "Во весь экран",
            exitFullscreen: "Выйти из полноэкранного режима",
            stopWatching: "Выйти из просмотра",
            viewingStopped: "Вы вышли из просмотра. Чтобы вернуться, нажмите «Подключить».",
            streamEnded: "Трансляция завершена. Чтобы попробовать снова, нажмите «Подключить».",
            wrongPin: "ПИН не подходит. Проверьте текущий ПИН в терминале на компьютере.",
            unsupportedCodec: "Этот браузер не предложил совместимый H.264 для WebRTC.",
            busy: "Уже выполняется подключение. Попробуйте ещё раз.",
            tooManyAttempts: "Слишком много неверных попыток. Подождите 30 секунд и попробуйте снова.",
            offerFailed: "Не удалось начать просмотр. Проверьте, что трансляция запущена.",
            playPrompt: "Нажмите «Воспроизвести», чтобы начать просмотр.",
            browserUnsupported: "Этот браузер не поддерживает просмотр через WebRTC.",
            connecting: "Подключаемся к компьютеру…",
            noPicture: "Связь установлена, но браузер не показал видео. Попробуйте запустить ubcast с --resolution 720p.",
            noNetwork: "Видео не получено. Проверьте локальную сеть и доступность UDP-порта.",
            disconnected: "Связь с компьютером прервалась. Подключитесь снова.",
            connectFailed: "Не удалось подключиться. Проверьте адрес и попробуйте снова.",
            invalidAddress: "Не удалось прочитать ПИН из адреса. Введите его вручную.",
            playFailed: "Браузер не смог воспроизвести видео."
        }
    };
    const messages = translations[language];
    let connection;
    let playbackTimeout;

    document.documentElement.lang = language;
    for (const element of document.querySelectorAll("[data-message]")) {
        element.textContent = messages[element.dataset.message];
    }
    for (const button of document.querySelectorAll("[data-label]")) {
        setControlLabel(button, messages[button.dataset.label]);
    }
    video.setAttribute("aria-label", messages.screenLabel);

    function setControlLabel(button, label) {
        button.setAttribute("aria-label", label);
        button.title = label;
    }

    function readPin(value) {
        const pin = value.replace(/[\s-]/g, "");
        return /^[0-9]{6}$/.test(pin) ? pin : null;
    }

    function releaseViewer(path, pin) {
        if (!path) {
            return;
        }
        fetch(path, {
            method: "DELETE",
            headers: { "Authorization": "Bearer " + pin },
            keepalive: true
        }).catch(function () {
            // ICE will notice the disconnection if the browser cannot deliver this request.
        });
    }

    async function watchViewer(attempt) {
        if (!attempt.path) {
            return;
        }
        const watcher = typeof AbortController === "function" ? new AbortController() : null;
        attempt.watcher = watcher;
        try {
            const response = await fetch(attempt.path, {
                headers: { "Authorization": "Bearer " + attempt.pin },
                signal: watcher ? watcher.signal : undefined
            });
            if (response.status === 204) {
                if (attempt.allowReconnect) {
                    returnToPairing(attempt, messages.connecting, false);
                    start(attempt.pin, true);
                } else {
                    returnToPairing(attempt, messages.streamEnded, false);
                }
            }
        } catch (error) {
            returnToPairing(attempt, messages.disconnected);
        }
    }

    function closeConnection(release = true) {
        window.clearTimeout(playbackTimeout);
        const previous = connection;
        connection = undefined;
        if (previous) {
            if (previous.watcher) {
                previous.watcher.abort();
            }
            previous.peer.close();
            if (release) {
                releaseViewer(previous.path, previous.pin);
            }
        }
        video.srcObject = null;
        video.muted = true;
    }

    function resetPanel() {
        document.body.classList.remove("playing");
        panel.hidden = false;
        fullscreen.hidden = true;
        stopWatching.hidden = true;
        sound.hidden = true;
        play.hidden = true;
        connect.disabled = false;
        leaveViewerFullscreen();
    }

    function returnToPairing(attempt, message, release = true) {
        if (connection !== attempt) {
            return;
        }
        closeConnection(release);
        resetPanel();
        status.textContent = message;
        input.focus();
    }

    function waitForCandidates(peer) {
        if (peer.iceGatheringState === "complete") {
            return Promise.resolve();
        }
        return new Promise(function (resolve) {
            function finish() {
                window.clearTimeout(deadline);
                peer.removeEventListener("icegatheringstatechange", onState);
                resolve();
            }
            function onState() {
                if (peer.iceGatheringState === "complete") {
                    finish();
                }
            }
            const deadline = window.setTimeout(finish, 1800);
            peer.addEventListener("icegatheringstatechange", onState);
        });
    }

    function describeResponse(statusCode) {
        switch (statusCode) {
            case 401:
                return messages.wrongPin;
            case 422:
                return messages.unsupportedCodec;
            case 409:
                return messages.busy;
            case 429:
                return messages.tooManyAttempts;
            default:
                return messages.offerFailed;
        }
    }

    function isSoundReady(attempt) {
        const track = attempt && attempt.audioTrack;
        return Boolean(track && !track.muted && track.readyState === "live");
    }

    function updateSoundControl() {
        const muted = video.muted;
        sound.hidden = !isSoundReady(connection) || !document.body.classList.contains("playing");
        setControlLabel(sound, muted ? messages.enableSound : messages.muteSound);
        sound.dataset.muted = muted ? "true" : "false";
    }

    function tryVideoPlayback(attempt) {
        video.play().catch(function () {
            if (connection === attempt && video.paused && !panel.hidden) {
                window.clearTimeout(playbackTimeout);
                status.textContent = messages.playPrompt;
                play.hidden = false;
                play.focus();
            }
        });
    }

    async function enableSound(attempt) {
        video.muted = false;
        try {
            await video.play();
        } catch (error) {
            if (connection === attempt) {
                // A browser may require a button press before playing audio.
                video.muted = true;
                tryVideoPlayback(attempt);
            }
        }
    }

    function tryAutoSound(attempt) {
        if (connection !== attempt || !video.srcObject || attempt.triedSound || !isSoundReady(attempt)) {
            return false;
        }
        attempt.triedSound = true;
        enableSound(attempt);
        return true;
    }

    function attachPlayback(attempt, videoTrack) {
        const tracks = [videoTrack];
        const audioTrack = attempt.audioTrack;
        if (audioTrack) {
            tracks.push(audioTrack);
            audioTrack.addEventListener("unmute", function () {
                tryAutoSound(attempt);
                updateSoundControl();
            });
            audioTrack.addEventListener("mute", updateSoundControl);
            audioTrack.addEventListener("ended", updateSoundControl);
        }

        // Some players only configure audio when srcObject is assigned. Attach both tracks at once.
        const remote = attempt.remoteStream;
        const remoteTracks = remote && remote.getTracks();
        video.srcObject = remoteTracks && remoteTracks.length === tracks.length
            && tracks.every(track => remoteTracks.includes(track)) ? remote : new MediaStream(tracks);
        if (!tryAutoSound(attempt)) {
            tryVideoPlayback(attempt);
        }
    }

    async function start(value, reconnecting = false) {
        const pin = readPin(value);
        if (!pin) {
            status.textContent = messages.pinPrompt;
            return;
        }
        input.value = "";
        if (connection && connection.pin === pin) {
            return;
        }
        if (typeof RTCPeerConnection !== "function" ||
            typeof RTCPeerConnection.prototype.addTransceiver !== "function") {
            status.textContent = messages.browserUnsupported;
            return;
        }

        // A new authenticated offer replaces the previous viewer on the server.
        closeConnection(false);
        resetPanel();
        status.textContent = messages.connecting;
        connect.disabled = true;

        let attempt;
        try {
            const peer = new RTCPeerConnection({ iceServers: [] });
            attempt = {
                peer, pin, path: null, remoteStream: null, audioTrack: null,
                triedSound: false, watcher: null, allowReconnect: !reconnecting
            };
            connection = attempt;
            playbackTimeout = window.setTimeout(function () {
                const hasMediaConnection = peer.iceConnectionState === "connected" ||
                    peer.iceConnectionState === "completed";
                returnToPairing(attempt, hasMediaConnection ? messages.noPicture : messages.noNetwork);
            }, 12000);

            const videoTransceiver = peer.addTransceiver("video", { direction: "recvonly" });
            const audioTransceiver = peer.addTransceiver("audio", { direction: "recvonly" });
            peer.ontrack = function (event) {
                if (connection !== attempt) {
                    return;
                }
                attempt.remoteStream = attempt.remoteStream || event.streams[0];
                if (event.track.kind === "audio") {
                    attempt.audioTrack = event.track;
                }
            };
            peer.oniceconnectionstatechange = function () {
                if (peer.iceConnectionState === "failed" || peer.iceConnectionState === "closed" ||
                    peer.iceConnectionState === "disconnected") {
                    returnToPairing(attempt, messages.disconnected);
                }
            };

            await peer.setLocalDescription(await peer.createOffer());
            await waitForCandidates(peer);
            if (connection !== attempt) {
                return;
            }

            const response = await fetch("/offer", {
                method: "POST",
                headers: {
                    "Authorization": "Bearer " + pin,
                    "Content-Type": "application/sdp"
                },
                body: peer.localDescription.sdp
            });
            const location = response.headers.get("Location");
            const path = location && /^\/viewer\/[0-9]{1,20}$/.test(location) ? location : null;
            if (connection !== attempt) {
                if (response.ok) {
                    releaseViewer(path, pin);
                }
                return;
            }
            if (!response.ok) {
                returnToPairing(attempt, describeResponse(response.status));
                return;
            }
            attempt.path = path;
            await peer.setRemoteDescription({ type: "answer", sdp: await response.text() });
            if (connection === attempt) {
                if (audioTransceiver.currentDirection === "recvonly") {
                    attempt.audioTrack = audioTransceiver.receiver.track;
                }
                attachPlayback(attempt, videoTransceiver.receiver.track);
                watchViewer(attempt);
            }
        } catch (error) {
            returnToPairing(attempt, messages.connectFailed);
        }
    }

    function readAddress() {
        try {
            const pin = readPin(decodeURIComponent(window.location.hash.slice(1)));
            if (pin) {
                input.value = pin;
                start(pin);
            } else if (autoConnect && !connection) {
                start("000000");
            }
        } catch (error) {
            status.textContent = messages.invalidAddress;
        }
    }

    form.addEventListener("submit", function (event) {
        event.preventDefault();
        start(input.value);
    });

    play.addEventListener("click", function () {
        const attempt = connection;
        video.play().catch(function () {
            returnToPairing(attempt, messages.playFailed);
        });
    });

    stopWatching.addEventListener("click", function () {
        if (connection) {
            returnToPairing(connection, messages.viewingStopped);
        }
    });

    sound.addEventListener("click", function () {
        const attempt = connection;
        if (isSoundReady(attempt)) {
            if (video.muted) {
                enableSound(attempt);
            } else {
                video.muted = true;
            }
        }
    });
    video.addEventListener("volumechange", updateSoundControl);

    function fitVideo() {
        const width = video.videoWidth;
        const height = video.videoHeight;
        if (!width || !height) {
            return;
        }
        const bounds = stage.getBoundingClientRect();
        const scale = Math.min(bounds.width / width, bounds.height / height);
        const fittedWidth = Math.max(1, Math.floor(width * scale));
        const fittedHeight = Math.max(1, Math.floor(height * scale));
        video.style.width = fittedWidth + "px";
        video.style.height = fittedHeight + "px";
        video.style.left = Math.floor(bounds.left + (bounds.width - fittedWidth) / 2) + "px";
        video.style.top = Math.floor(bounds.top + (bounds.height - fittedHeight) / 2) + "px";
    }

    function showPlayback() {
        if (!connection || video.paused || !video.videoWidth) {
            return;
        }
        const wasPlaying = document.body.classList.contains("playing");
        connection.allowReconnect = true;
        window.clearTimeout(playbackTimeout);
        fitVideo();
        document.body.classList.add("playing");
        panel.hidden = true;
        fullscreen.hidden = !canFullscreen;
        stopWatching.hidden = false;
        updateSoundControl();
        if (!wasPlaying) {
            enterViewerFullscreen();
            const firstControl = canFullscreen ? fullscreen : stopWatching;
            firstControl.focus();
        }
    }

    video.addEventListener("loadedmetadata", fitVideo);
    video.addEventListener("playing", showPlayback);
    video.addEventListener("resize", showPlayback);
    window.addEventListener("resize", fitVideo);

    function isViewerFullscreen() {
        return (document.fullscreenElement || document.webkitFullscreenElement) === stage;
    }

    async function leaveViewerFullscreen() {
        try {
            if (isViewerFullscreen() && exitFullscreen) {
                await exitFullscreen.call(document);
            }
        } catch (error) {
            // The connection panel is usable even if the browser refuses to leave fullscreen.
        }
    }

    async function enterViewerFullscreen() {
        if (!canFullscreen || isViewerFullscreen()) {
            return;
        }
        try {
            await requestFullscreen.call(stage);
        } catch (error) {
            // Browsers may require a user gesture before allowing fullscreen.
        }
    }

    fullscreen.addEventListener("click", async function () {
        if (isViewerFullscreen()) {
            await leaveViewerFullscreen();
            return;
        }
        await enterViewerFullscreen();
    });

    function updateFullscreenControl() {
        const active = isViewerFullscreen();
        fitVideo();
        window.requestAnimationFrame(fitVideo);
        fullscreen.dataset.active = active ? "true" : "false";
        setControlLabel(fullscreen, active ? messages.exitFullscreen : messages.fullscreen);
        if (active && !document.body.classList.contains("playing")) {
            leaveViewerFullscreen();
        }
    }

    document.addEventListener("fullscreenchange", updateFullscreenControl);
    document.addEventListener("webkitfullscreenchange", updateFullscreenControl);
    window.addEventListener("pagehide", function () {
        closeConnection();
        resetPanel();
    });
    window.addEventListener("pageshow", function (event) {
        if (event.persisted) {
            readAddress();
        }
    });
    window.addEventListener("hashchange", readAddress);
    window.addEventListener("load", function () {
        if (!connection) {
            input.focus();
        }
    });
    readAddress();
})();
