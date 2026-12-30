// WebSocket client for Veiled Court
// Handles all server communication

class GameClient {
  constructor() {
    this.ws = null;
    this.sessionId = null;
    this.spirit = null;
    this.boardSize = 19;
    this.playerColor = 'white';
    this.currentTurn = 1; // 1 = black, 2 = white
    this.moveNumber = 0;
    this.reconnectAttempts = 0;
    this.maxReconnectAttempts = 5;
  }

  // The game server is the host that served this page
  wsUrl() {
    const protocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
    return `${protocol}//${window.location.host}/ws`;
  }

  connect() {
    const wsUrl = this.wsUrl();

    console.log('Connecting to WebSocket:', wsUrl);

    this.ws = new WebSocket(wsUrl);

    this.ws.onopen = () => {
      console.log('Connected to game server');
      this.reconnectAttempts = 0;

      // If we have a session, resume it instead of waiting for initGame
      const savedSession = sessionStorage.getItem('sessionId');
      if (savedSession) {
        this.send({ type: 'ResumeGame', session_id: savedSession });
      }
    };

    this.ws.onmessage = (event) => {
      try {
        const msg = JSON.parse(event.data);
        console.log('Received message:', msg);
        this.handleMessage(msg);
      } catch (err) {
        console.error('Failed to parse message:', err);
      }
    };

    this.ws.onerror = (error) => {
      console.error('WebSocket error:', error);
    };

    this.ws.onclose = () => {
      console.log('Disconnected from game server');
      this.attemptReconnect();
    };
  }

  attemptReconnect() {
    if (this.reconnectAttempts < this.maxReconnectAttempts) {
      this.reconnectAttempts++;
      const delay = Math.min(1000 * Math.pow(2, this.reconnectAttempts), 10000);
      console.log(`Reconnecting in ${delay}ms (attempt ${this.reconnectAttempts})`);

      setTimeout(() => {
        this.connect();
      }, delay);
    } else {
      console.error('Max reconnection attempts reached');
      this.showWithdrawn();
    }
  }

  initGame(spirit, boardSize, playerColor) {
    this.spirit = spirit;
    this.boardSize = boardSize;
    this.playerColor = playerColor;

    const message = {
      type: 'InitGame',
      spirit: spirit,
      board_size: boardSize,
      player_color: playerColor
    };

    console.log('Initializing game:', message);
    this.send(message);
  }

  makeMove(coord) {
    const message = {
      type: 'Move',
      coord: coord
    };

    console.log('Making move:', message);
    this.send(message);
  }

  pass() {
    const message = { type: 'Pass' };
    console.log('Passing');
    this.send(message);
  }

  resign() {
    const message = { type: 'Resign' };
    console.log('Resigning');
    this.send(message);
  }

  requestReview() {
    const message = { type: 'RequestReview' };
    console.log('Requesting review');
    this.send(message);
  }

  send(message) {
    if (this.ws && this.ws.readyState === WebSocket.OPEN) {
      this.ws.send(JSON.stringify(message));
    } else {
      console.error('WebSocket not connected');
      if (this.reconnectAttempts >= this.maxReconnectAttempts) this.showWithdrawn();
    }
  }

  handleMessage(msg) {
    switch (msg.type) {
      case 'GameStarted':
        this.handleGameStarted(msg);
        break;

      case 'BoardUpdate':
        this.handleBoardUpdate(msg);
        break;

      case 'BotThinking':
        this.handleBotThinking();
        break;

      case 'KoActive':
        this.handleKoActive(msg);
        break;

      case 'GameOver':
        this.handleGameOver(msg);
        break;

      case 'ReviewReady':
        this.handleReviewReady(msg);
        break;

      case 'Error':
        this.handleError(msg);
        break;

      default:
        console.warn('Unknown message type:', msg.type);
    }
  }

  handleGameStarted(msg) {
    console.log('Game started:', msg);
    this.sessionId = msg.session_id;
    this.boardSize = msg.board_size;

    // Persist session ID so we can resume after sleep/reload
    sessionStorage.setItem('sessionId', msg.session_id);
  }

  handleBoardUpdate(msg) {
    console.log('Board update:', msg);

    // Clear thinking state
    document.body.classList.remove('bot-thinking');
    this.setTurnIndicator('player');

    // Update board state
    if (window.boardRenderer) {
      boardRenderer.setBoard(msg.board);

      // Update last move indicator
      const passed = (msg.last_move || '').toLowerCase() === 'pass';
      if (passed) {
        boardRenderer.lastMove = null;
        boardRenderer.draw();
      } else if (msg.last_move) {
        const coord = this.parseCoord(msg.last_move);
        if (coord) {
          boardRenderer.setLastMove(coord.x, coord.y);
        }
      }

      // Say so when the spirit passes: the player may pass too, which ends the game
      const nameEl = document.getElementById('spirit-name');
      if (nameEl) {
        if (!nameEl.dataset.name) nameEl.dataset.name = nameEl.textContent;
        const mover = (msg.move_number || 0) % 2 === 1 ? 'black' : 'white';
        const spiritPassed = passed && mover !== this.playerColor;
        nameEl.textContent = spiritPassed ? `${nameEl.dataset.name} passes` : nameEl.dataset.name;
        nameEl.classList.toggle('passed', spiritPassed);
      }

      // Update move counter
      this.moveNumber = msg.move_number || 0;
      document.getElementById('move-count').textContent = `Move ${this.moveNumber}`;

      // Update turn indicator
      this.currentTurn = (this.moveNumber % 2 === 0) ? 1 : 2;
      const turnText = this.currentTurn === 1 ? 'Black to play' : 'White to play';
      document.getElementById('current-turn').textContent = turnText;

      // Update Jaguar palette if needed
      if (this.spirit === 'jaguar' && window.updateJaguarPalette) {
        updateJaguarPalette(this.moveNumber);
      }
    }
  }

  handleBotThinking() {
    console.log('Bot is thinking...');
    document.body.classList.add('bot-thinking');
    this.setTurnIndicator('bot');
  }

  setTurnIndicator(who) {
    const screen = document.getElementById('game-screen');
    if (!screen) return;
    screen.classList.remove('turn-bot', 'turn-player');
    screen.classList.add(who === 'bot' ? 'turn-bot' : 'turn-player');
  }

  handleKoActive(msg) {
    console.log('Ko active:', msg);

    // Apply Crow ko-dim effect
    if (this.spirit === 'crow') {
      document.body.classList.add('ko-dim');

      // Highlight ko threats
      if (msg.threats && window.boardRenderer) {
        // TODO: Implement ko threat highlighting on board
        console.log('Ko threats:', msg.threats);
      }
    }
  }

  handleGameOver(msg) {
    console.log('Game over:', msg);

    // Clear saved session — game is done
    sessionStorage.removeItem('sessionId');

    // Hide game controls
    document.getElementById('controls').style.display = 'none';
    document.getElementById('submit-bar').style.display = 'none';

    // Show game-over UI with Review / New Game options
    const gameOverDiv = document.getElementById('game-over');
    if (gameOverDiv) {
      const accent = getComputedStyle(document.body).getPropertyValue('--accent').trim();
      const secondary = getComputedStyle(document.body).getPropertyValue('--board-secondary').trim();

      gameOverDiv.innerHTML = `
        <div id="game-over-text">${this.resultText(msg)}</div>
        <div id="game-over-buttons">
          <button id="review-btn">Review</button>
          <button id="new-game-btn">New Game</button>
        </div>
      `;
      gameOverDiv.style.display = 'flex';

      document.getElementById('review-btn').addEventListener('click', () => {
        gameOverDiv.innerHTML = '<div id="review-loading"><div id="loading-spirit"></div></div>';
        this.requestReview();
      });

      document.getElementById('new-game-btn').addEventListener('click', () => {
        sessionStorage.removeItem('sessionId');
        window.location.href = '/';
      });
    }
  }

  // "White wins by 12.5" after two passes, "White wins" after a resignation
  resultText(msg) {
    if (msg.reason === 'passes') {
      if (msg.margin == null) return 'Both passed';
      if (!msg.winner) return 'A drawn game';
      return `${msg.winner} wins by ${msg.margin}`;
    }
    return `${msg.winner} wins`;
  }

  handleReviewReady(msg) {
    console.log('Review ready:', msg.analysis.length, 'positions');

    // Store review data for the review page
    sessionStorage.setItem('reviewData', JSON.stringify({
      analysis: msg.analysis,
      boards: msg.boards,
      board_size: msg.board_size,
    }));

    // Navigate to review screen
    window.location.href = '/review.html';
  }

  handleError(msg) {
    console.error('Server error:', msg);

    // Session gone — return to spirit selection
    if (msg.message === 'Session expired') {
      sessionStorage.removeItem('sessionId');
      window.location.href = '/';
      return;
    }

    this.showError(msg.message || 'An error occurred');
  }

  parseCoord(coordStr) {
    // Parse GTP coordinate like "Q16" into {x, y}
    // GTP skips 'I' so: A=0, B=1, ..., H=7, J=8, K=9, ...
    if (!coordStr || coordStr.length < 2) return null;

    let col = coordStr.charCodeAt(0) - 65; // A=0, B=1, etc.
    if (col > 7) col--; // Skip 'I': J becomes 8 instead of 9
    const row = this.boardSize - parseInt(coordStr.substring(1)); // GTP rows count from bottom

    if (col >= 0 && col < this.boardSize && row >= 0 && row < this.boardSize) {
      return { x: col, y: row };
    }
    return null;
  }

  coordToGTP(x, y) {
    // Convert {x, y} to GTP coordinate like "Q16"
    // GTP skips 'I' so: 0=A, 1=B, ..., 7=H, 8=J, 9=K, ...
    let col = x;
    if (col >= 8) col++; // Skip 'I'
    const colChar = String.fromCharCode(65 + col);
    const row = this.boardSize - y; // GTP rows count from bottom
    return `${colChar}${row}`;
  }

  showError(message) {
    // Simple error display
    alert(message);
  }

  // The game server is gone (it was stopped or restarted) — say so
  // calmly and offer the way back instead of leaving a dead page.
  showWithdrawn() {
    if (document.getElementById('withdrawn')) return;
    sessionStorage.removeItem('sessionId');
    const el = document.createElement('div');
    el.id = 'withdrawn';
    el.innerHTML = `
      <div class="withdrawn-line">the spirit has withdrawn to rest</div>
      <a class="withdrawn-back" href="/index.html">return to the court</a>
    `;
    document.body.appendChild(el);
  }
}

// Create global instance
const gameClient = new GameClient();
window.gameClient = gameClient;
