// The toast: a message that shows for a while.

function showNotice(notice) {
  // On a phone the player card says it too (Switching to ..., Starts in ..., the state), so the pills for a
  // switch (Loading, Playing, Paused, Stopped) would only repeat it, one after the other. The volume is the
  // exception: the phone card has no number for it, so its pill is the only feedback.
  const feedback = /^(Volume \d+|Muted|Unmuted)$/.test(notice.text);
  if (notice.echo && !feedback) return;
  const element = byId("deck_player__notice");
  element.textContent = notice.text;
  element.className = `part_toast is_shown${notice.error ? " is_error" : ""}`;
  clearTimeout(noticeTimer);
  // time to read it, longer for an error, then it fades
  const hold = 3000 + 45 * notice.text.length + (notice.error ? 4000 : 0);
  noticeTimer = setTimeout(() => element.classList.remove("is_shown"), hold);
}
