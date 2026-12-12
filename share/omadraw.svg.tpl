<svg xmlns="http://www.w3.org/2000/svg" width="512" height="512" viewBox="0 0 512 512">
  <title>Omadraw</title>
  <desc>An infinite dot-grid canvas seen from the front: a board with a selected node, a connected circle node linked by a rounded-elbow connector arrow, and a drafting stylus breaking the top-right edge, each piece with a hard shadow.</desc>
  <defs>
    <linearGradient id="omadraw-node-grad" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="{{ icon_main }}"/>
      <stop offset="100%" stop-color="{{ icon_main_end }}"/>
    </linearGradient>
  </defs>
  <!-- Infinite canvas board with hard vertical offset shadow -->
  <rect x="48" y="76" width="388" height="388" rx="34" fill="{{ icon_shadow }}"/>
  <rect x="48" y="64" width="388" height="388" rx="34" fill="{{ icon_body }}" stroke="{{ icon_edge }}" stroke-width="5"/>
  <!-- Centered 4x4 infinite-canvas dot grid -->
  <g fill="{{ icon_edge }}" opacity="0.65">
    <circle cx="110" cy="126" r="5.5"/>
    <circle cx="198" cy="126" r="5.5"/>
    <circle cx="286" cy="126" r="5.5"/>
    <circle cx="374" cy="126" r="5.5"/>
    <circle cx="110" cy="214" r="5.5"/>
    <circle cx="198" cy="214" r="5.5"/>
    <circle cx="286" cy="214" r="5.5"/>
    <circle cx="374" cy="214" r="5.5"/>
    <circle cx="110" cy="302" r="5.5"/>
    <circle cx="198" cy="302" r="5.5"/>
    <circle cx="286" cy="302" r="5.5"/>
    <circle cx="374" cy="302" r="5.5"/>
    <circle cx="110" cy="390" r="5.5"/>
    <circle cx="198" cy="390" r="5.5"/>
    <circle cx="286" cy="390" r="5.5"/>
    <circle cx="374" cy="390" r="5.5"/>
  </g>
  <!-- Crisp rounded-elbow connector arrow with hard shadow -->
  <g>
    <path d="M 154 238 L 154 316 Q 154 360 198 360 L 234 360" fill="none" stroke="{{ icon_shadow }}" stroke-width="14" stroke-linecap="round" stroke-linejoin="round" transform="translate(0, 8)"/>
    <path d="M 212 338 L 236 360 L 212 382" fill="none" stroke="{{ icon_shadow }}" stroke-width="14" stroke-linecap="round" stroke-linejoin="round" transform="translate(0, 8)"/>
    <path d="M 154 238 L 154 316 Q 154 360 198 360 L 234 360" fill="none" stroke="{{ icon_orange }}" stroke-width="14" stroke-linecap="round" stroke-linejoin="round"/>
    <path d="M 212 338 L 236 360 L 212 382" fill="none" stroke="{{ icon_orange }}" stroke-width="14" stroke-linecap="round" stroke-linejoin="round"/>
  </g>
  <!-- Selected primary node with vector bounding box and handles -->
  <g>
    <rect x="78" y="114" width="152" height="108" rx="20" fill="{{ icon_shadow }}"/>
    <rect x="78" y="104" width="152" height="108" rx="20" fill="url(#omadraw-node-grad)"/>
    <rect x="98" y="126" width="80" height="14" rx="7" fill="{{ icon_shadow }}" opacity="0.30"/>
    <rect x="98" y="148" width="50" height="10" rx="5" fill="{{ icon_shadow }}" opacity="0.20"/>
    <rect x="72" y="98" width="164" height="120" rx="4" fill="none" stroke="{{ icon_main_end }}" stroke-width="2.5" opacity="0.85"/>
    <rect x="65" y="91" width="14" height="14" rx="3.5" fill="{{ icon_paper }}" stroke="{{ icon_contrast }}" stroke-width="2.5"/>
    <rect x="229" y="91" width="14" height="14" rx="3.5" fill="{{ icon_paper }}" stroke="{{ icon_contrast }}" stroke-width="2.5"/>
    <rect x="65" y="211" width="14" height="14" rx="3.5" fill="{{ icon_paper }}" stroke="{{ icon_contrast }}" stroke-width="2.5"/>
    <rect x="229" y="211" width="14" height="14" rx="3.5" fill="{{ icon_paper }}" stroke="{{ icon_contrast }}" stroke-width="2.5"/>
  </g>
  <!-- Connected paper circle node -->
  <g>
    <circle cx="302" cy="370" r="46" fill="{{ icon_shadow }}"/>
    <circle cx="302" cy="360" r="46" fill="{{ icon_paper }}"/>
    <circle cx="302" cy="360" r="22" fill="none" stroke="{{ icon_ink }}" stroke-width="5" opacity="0.60"/>
  </g>
  <!-- Sculptural drafting stylus breaking top-right edge -->
  <g>
    <g transform="translate(0, 10) rotate(-45 380 144)">
      <path d="M 292 116 L 466 116 A 28 28 0 0 1 466 172 L 292 172 L 242 150 Q 232 144 242 138 Z" fill="{{ icon_shadow }}"/>
    </g>
    <g transform="rotate(-45 380 144)">
      <path d="M 292 116 L 466 116 A 28 28 0 0 1 466 172 L 292 172 Z" fill="{{ icon_mark }}"/>
      <rect x="304" y="124" width="156" height="10" rx="5" fill="{{ icon_paper }}" opacity="0.28"/>
      <rect x="292" y="116" width="14" height="56" fill="{{ icon_contrast }}"/>
      <path d="M 292 116 L 242 138 Q 232 144 242 150 L 292 172 Z" fill="{{ icon_paper }}"/>
      <path d="M 256 132 L 238 140 Q 231 144 238 148 L 256 156 Z" fill="{{ icon_main }}"/>
    </g>
  </g>
</svg>
