/* Flies a rigid body with the digital autopilot of Comanche 055, the program of
 * Apollo 11's command module itself, run by the emulator yaAGC. record.sh builds it
 * and runs it. Names in capitals are the program's, and numbers from 0 on are octal.
 *
 * First line: the arguments. Second line: the gimbal angles when the autopilot was
 * turned on or given its task. Then for every cycle, each for roll, pitch and yaw:
 *   the gimbal angles that it read (RHO)        [360/2^15 deg]
 *   what it took the rates for (ADOT)           [450/2^28 deg/s]
 *   how far off it took the attitude (ERRORX)   [180/2^14 deg]
 *   how long it fired, as if one jet (DFT)      [1/1600 s]
 */
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "yaAGC.h"
#include "agc_engine.h"

static const double DEG = M_PI / 180;
static const double CYCLE = 11.71875e-6; /* of the memory [s] */
static const double QUADS = 7.25;        /* the jets' axes from the body's [deg] */
static const double TORQUE = 700 * 0.3048 * 4.448221615; /* of a jet [N m] */

/* Erasable memory, by bank and address. */
#define E2(address) agc.Erasable[(address) >> 8][(address) & 0377]
#define E6(address) agc.Erasable[6][(address) - 01400]
enum { CDUX = 032, FLAGWRD6 = 0102, IMODES33 = 01321, HOLDFLAG = 01332 };
enum {
  DAPDATR1 = 01466, DAPDATR2 = 01467, IXX = 01470, IAVG = 01471, WBODY = 01525,
  ADOT = 01533, DFT = 01547, ERRORX = 01567, DELCDUX = 01575, RHO = 01635,
  CDUXD = 01646, ADB = 01655
};
/* Places in the program, by bank and address. */
enum {
  KMATRIX = 0212350,  /* the rates are ready */
  KALUPDT = 0213146,  /* turned on, but has no rates yet */
  JETSLECT = 0172552  /* the errors are ready */
};

static agc_t agc;
static int channel5, channel6, restarts;

/* What the emulator asks of the spacecraft. */
void ChannelOutput(agc_t *state, int channel, int value) {
  if (channel == 7) state->InputChannel[7] = state->OutputChannel7 = value & 0160;
  if (channel == 5) channel5 = value;
  if (channel == 6) channel6 = value;
  if (channel == 077 && value) restarts++;
}
int ChannelInput(agc_t *state) { (void)state; return 0; }
void ChannelRoutine(agc_t *state) { (void)state; }
void ShiftToDeda(agc_t *state, int data) { (void)state; (void)data; }
void RequestRadarData(agc_t *state) { (void)state; }
void BacktraceAdd(agc_t *state, int cause) { (void)state; (void)cause; }

/* Ones' complement, in one word and in two. */
static int word(long n) { return n < 0 ? 077777 & ~-n : n; }
static long number(int w) { return w & 040000 ? -(long)(077777 & ~w) : w & 077777; }
static void store(int address, double fraction) {
  long n = lround(fabs(fraction) * (1 << 28)), sign = fraction < 0 ? -1 : 1;
  E6(address) = word(sign * (n >> 14));
  E6(address + 1) = word(sign * (n & 037777));
}
static int gimbal(double deg) { return lround(deg / 360 * 32768) & 077777; }

static double angles[3], rates[3]; /* of the gimbals, and about the jets' axes [deg, /s] */
static double per_jet[3];          /* [deg/s^2] */
static double gyroscopic;          /* (iavg - ixx) / iavg */

/* Jets on about an axis, less those that turn it the other way. */
static int jets(int axis) {
  static const int positive[3] = {0120, 005, 0120}, negative[3] = {0240, 012, 0240};
  int channel = axis == 0 ? channel6 : channel5;
  return __builtin_popcount(channel & positive[axis]) -
         __builtin_popcount(channel & negative[axis]);
}

static void move(void) {
  enum { EVERY = 8 };
  static int n;
  /* Euler's equations. The moment is the same about every axis across the roll one. */
  double turned = gyroscopic * rates[0] * DEG * CYCLE;
  double across[2] = {rates[1] + turned * rates[2], rates[2] - turned * rates[1]};
  rates[1] = across[0];
  rates[2] = across[1];
  for (int i = 0; i < 3; i++) rates[i] += per_jet[i] * jets(i) * CYCLE;
  if (++n % EVERY) return;
  double c = cos((angles[0] - QUADS) * DEG), s = sin((angles[0] - QUADS) * DEG);
  double pitch = (c * rates[1] - s * rates[2]) / cos(angles[2] * DEG);
  double turn[3] = {rates[0] - sin(angles[2] * DEG) * pitch, pitch, s * rates[1] + c * rates[2]};
  for (int i = 0; i < 3; i++) {
    angles[i] += turn[i] * EVERY * CYCLE;
    E2(CDUX + i) = gimbal(angles[i]);
  }
}

static long left;    /* cycles to record */
static int first[3]; /* the gimbal angles before them */
static void record(void) {
  static int before, started, open, off[3], fired[3];
  int place = ((agc.Erasable[0][4] >> 10) & 037) << 12 | (agc.Erasable[0][5] & 07777);
  if (place != before && left > 0) {
    if (place == KALUPDT && !started)
      for (int i = 0; i < 3; i++) first[i] = E6(RHO + i);
    if (place == JETSLECT)
      for (int i = 0; i < 3; i++) off[i] = number(E6(ERRORX + i));
    if (place == KMATRIX) {
      if (!started) printf("%d,%d,%d\n", first[0], first[1], first[2]);
      started = 1;
      if (open) printf(",%d,%d,%d,%d,%d,%d\n", off[0], off[1], off[2], fired[0], fired[1], fired[2]);
      open = --left > 0;
      if (open) {
        printf("%d,%d,%d", E6(RHO), E6(RHO + 1), E6(RHO + 2));
        for (int i = 0; i < 3; i++)
          printf(",%ld", number(E6(ADOT + 2 * i)) * 16384 + number(E6(ADOT + 2 * i + 1)));
      }
    }
  }
  /* The filter has used DFT by KMATRIX, and the jet selection sets it anew. */
  for (int i = 0; i < 3; i++) fired[i] = number(E6(DFT + i));
  before = place;
}

static void step(void) { agc_engine(&agc); move(); record(); }
static void run(double seconds) { for (long i = lround(seconds / CYCLE); i > 0; i--) step(); }
static void verb(int tens, int ones) {
  const int keys[4] = {021, tens, ones, 034}; /* VERB, the digits and ENTR */
  for (int i = 0; i < 4; i++) {
    agc.InputChannel[015] = keys[i];
    agc.InterruptRequests[5] = 1;
    run(0.3);
  }
}

int main(int argc, char **argv) {
  if (argc != 16) {
    fprintf(stderr, "fly rope on|hold|roll deadband quads roll pitch yaw"
                    " rate rate rate ixx iavg roll-rate ahead seconds\n");
    return 2;
  }
  for (int i = 2; i < argc; i++) printf("%s%c", argv[i], i < argc - 1 ? ',' : '\n');
  const char *task = argv[2];
  double deadband = atof(argv[3]), spin[3];
  for (int i = 0; i < 3; i++) { angles[i] = atof(argv[5 + i]); spin[i] = atof(argv[8 + i]); }
  double ixx = atof(argv[11]), iavg = atof(argv[12]);
  double roll_rate = atof(argv[13]), ahead = atof(argv[14]);
  long cycles = lround(atof(argv[15]) * 10) + 1;
  per_jet[0] = TORQUE / ixx / DEG;
  per_jet[1] = per_jet[2] = TORQUE / iavg / DEG;
  gyroscopic = (iavg - ixx) / iavg;

  if (agc_engine_init(&agc, argv[1], NULL, 0)) { fprintf(stderr, "no rope\n"); return 1; }
  for (int channel = 030; channel <= 033; channel++) agc.InputChannel[channel] = 077777;
  agc.InputChannel[030] &= ~(0400 | 040000); /* platform on, and not too warm */
  run(130);                                  /* it waits for the platform to spin up */
  agc.InputChannel[031] = 037777;            /* under the computer's control, AUTO */
  verb(3, 6);                                /* fresh start */
  run(25);

  /* What the crew keys in with verb 48, and what follows from aligning the platform. */
  E6(DAPDATR1) = 021100; /* with the LM, deadband 0.5 deg */
  E6(DAPDATR2) = strtol(argv[4], NULL, 8);
  E6(IXX) = lround(ixx / (1 << 20) * 16384);
  E6(IAVG) = lround(iavg / (1 << 20) * 16384);
  E2(IMODES33) &= ~040;

  int restarts_before = restarts;
  if (!strcmp(task, "on")) {
    memcpy(rates, spin, sizeof rates);
    left = cycles;
  }
  verb(4, 6); /* autopilot on */
  if (strcmp(task, "on")) {
    run(5);
    E6(ADB) = lround(deadband / 180 * 16384);
    if (!strcmp(task, "roll")) {
      for (int i = 0; i < 3; i++) {
        E6(CDUXD + 2 * i) = gimbal(angles[i] + (i == 0 ? ahead : 0));
        E6(CDUXD + 2 * i + 1) = 0;
      }
      store(WBODY, roll_rate / 450);
      store(DELCDUX, roll_rate * 0.1 / 180);
      E2(HOLDFLAG) = word(-1);
    }
    memcpy(rates, spin, sizeof rates);
    for (int i = 0; i < 3; i++) first[i] = E6(RHO + i);
    left = cycles;
  }
  /* A cycle takes 0.1 s, and the first is a second after the autopilot is on at most. */
  for (long i = lround((cycles * 0.1 + 5) / CYCLE); left > 0 && i > 0; i--) step();
  if (left > 0 || restarts != restarts_before || (E2(FLAGWRD6) & 060000) != 020000) {
    fprintf(stderr, "the autopilot did not stay on\n");
    return 1;
  }
  return 0;
}
