(() => {
  if (location.origin !== 'https://discord.com' || window !== window.top ||
      !/^\/(app\/?$|channels\/)/.test(location.pathname)) return null;

  // Discord has shipped both name_hash and _hash-name CSS module classes.
  const classes = name => `:is([class~="${name}"], [class^="${name}_"], [class*=" ${name}_"],
    [class^="${name}-"], [class*=" ${name}-"], [class$="-${name}"], [class*="-${name} "])`;
  const panels = document.querySelector('[aria-label="User status and settings"]') ??
    document.querySelector(classes('panels'));
  const wrapper = classes('avatarWrapper');
  const title = panels?.querySelector(`${classes('panelTitleContainer')} ${classes('title')}`) ??
    panels?.querySelector(`${classes('nameTag')} ${classes('panelTitle')}`);
  const handle = panels?.querySelector(`${classes('hoverRoll')} ${classes('hovered')}`);
  const account = document.querySelector('[aria-label="Manage profile and status"]') ??
    title?.closest(wrapper) ?? panels?.querySelector(wrapper);
  const cdnAvatar = /^https:\/\/(?:cdn\.discordapp\.com|media\.discordapp\.net)\/(?:embed\/)?avatars\//;
  const avatarsIn = root => {
    const urls = new Set();
    for (const image of root.querySelectorAll('img, image')) {
      const source = [image.currentSrc, image.getAttribute('src'), image.getAttribute('href'),
        image.getAttribute('xlink:href')].find(value => cdnAvatar.test(value));
      if (source) urls.add(source);
    }
    return [...urls];
  };

  let avatar = account ? avatarsIn(account)[0] : null;
  for (let parent = title?.parentElement; !avatar && parent && parent !== panels; parent = parent.parentElement) {
    const images = avatarsIn(parent);
    if (images.length > 1) break;
    if (images.length === 1) avatar = images[0];
  }

  // The own-account control is at the bottom of Discord's left sidebar.
  // Support responsive variants that render the avatar beside the button.
  if (!avatar && panels) {
    const images = avatarsIn(panels);
    if (images.length === 1) avatar = images[0];
  }
  if (!avatar) {
    const candidates = new Set();
    const panel = account ?? panels;
    const bounds = panel?.getBoundingClientRect();
    for (const image of document.querySelectorAll('img, image')) {
      const rect = image.getBoundingClientRect();
      if (rect.width < 16 || rect.height < 16 || rect.width > 90 || rect.height > 90) continue;
      const bottomLeft = rect.left >= 0 && rect.left < 100 &&
        rect.bottom <= innerHeight && rect.top > innerHeight - 80;
      const inAccount = bounds && rect.left >= bounds.left - 16 &&
        rect.right <= bounds.right + 16 && rect.top >= bounds.top - 8 &&
        rect.bottom <= bounds.bottom + 8;
      if (!bottomLeft && !inAccount) continue;
      const source = [image.currentSrc, image.getAttribute('src'), image.getAttribute('href'),
        image.getAttribute('xlink:href')].find(value => cdnAvatar.test(value));
      if (source) candidates.add(source);
    }
    if (candidates.size === 1) avatar = [...candidates][0];
  }

  return {
    name: title?.getClientRects().length ? title.innerText.trim() : null,
    avatar: avatar ?? null,
    username: handle?.textContent.trim() || null,
  };
})()
