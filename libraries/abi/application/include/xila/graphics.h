#ifndef XILA_GRAPHICS_H
#define XILA_GRAPHICS_H

#include <stddef.h>
#include <stdbool.h>
#include <stdint.h>

#define XILA_GRAPHICS_ABI_MAJOR 1

#define XILA_GRAPHICS_ABI_MINOR 2

#define XILA_GRAPHICS_FEATURE_GRAPHICS 1

#define XILA_GRAPHICS_FEATURE_FILE_BROWSER 2

#define XILA_GRAPHICS_EVENT_RECORD_VERSION 1

#define XILA_GRAPHICS_EVENT_HAS_TARGET 1

#define XILA_GRAPHICS_EVENT_HAS_KEY 2

#define XILA_GRAPHICS_EVENT_HAS_POINTER 4

#define XILA_GRAPHICS_KEY_CHARACTER_BASE 256

#define XILA_GRAPHICS_FLEX_COLUMN (1 << 0)

#define XILA_GRAPHICS_FLEX_WRAP (1 << 2)

#define XILA_GRAPHICS_FLEX_REVERSE (1 << 3)

#define XILA_GRAPHICS_OBJECT_FLAG_LAYOUT_1 (1 << 23)

#define XILA_GRAPHICS_PART_MAIN 0

#define XILA_GRAPHICS_PART_SCROLLBAR 65536

#define XILA_GRAPHICS_PART_INDICATOR 131072

#define XILA_GRAPHICS_PART_KNOB 196608

#define XILA_GRAPHICS_PART_SELECTED 262144

#define XILA_GRAPHICS_PART_ITEMS 327680

#define XILA_GRAPHICS_PART_CURSOR 393216

#define XILA_GRAPHICS_PART_CUSTOM_FIRST 524288

#define XILA_GRAPHICS_PART_ANY 983040

#define XILA_GRAPHICS_COORD_TYPE_SHIFT 29

#define XILA_GRAPHICS_COORD_TYPE_MASK (3 << XILA_GRAPHICS_COORD_TYPE_SHIFT)

#define XILA_GRAPHICS_COORD_TYPE_PX (0 << XILA_GRAPHICS_COORD_TYPE_SHIFT)

#define XILA_GRAPHICS_COORD_TYPE_SPEC (1 << XILA_GRAPHICS_COORD_TYPE_SHIFT)

#define XILA_GRAPHICS_COORD_TYPE_PX_NEG (3 << XILA_GRAPHICS_COORD_TYPE_SHIFT)

#define XILA_GRAPHICS_COORD_MAX ((1 << XILA_GRAPHICS_COORD_TYPE_SHIFT) - 1)

#define XILA_GRAPHICS_COORD_MIN -XILA_GRAPHICS_COORD_MAX

#define XILA_GRAPHICS_KEY_UP 17

#define XILA_GRAPHICS_KEY_DOWN 18

#define XILA_GRAPHICS_KEY_RIGHT 19

#define XILA_GRAPHICS_KEY_LEFT 20

#define XILA_GRAPHICS_KEY_ESC 27

#define XILA_GRAPHICS_KEY_DEL 127

#define XILA_GRAPHICS_KEY_BACKSPACE 8

#define XILA_GRAPHICS_KEY_ENTER 10

#define XILA_GRAPHICS_KEY_NEXT 9

#define XILA_GRAPHICS_KEY_PREV 11

#define XILA_GRAPHICS_KEY_HOME 2

#define XILA_GRAPHICS_KEY_END 3

/**
 * Xila window close request. This is the third custom event.
 */
#define XILA_GRAPHICS_EVENT_CLOSE_REQUESTED 82

enum XilaGraphicsFlexFlow
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
  XILA_GRAPHICS_FLEX_FLOW_ROW = 0,
  XILA_GRAPHICS_FLEX_FLOW_COLUMN = (uint32_t)XILA_GRAPHICS_FLEX_COLUMN,
  XILA_GRAPHICS_FLEX_FLOW_ROW_WRAP = (uint32_t)XILA_GRAPHICS_FLEX_WRAP,
  XILA_GRAPHICS_FLEX_FLOW_ROW_REVERSE = (uint32_t)XILA_GRAPHICS_FLEX_REVERSE,
  XILA_GRAPHICS_FLEX_FLOW_ROW_WRAP_REVERSE = ((uint32_t)XILA_GRAPHICS_FLEX_WRAP | (uint32_t)XILA_GRAPHICS_FLEX_REVERSE),
  XILA_GRAPHICS_FLEX_FLOW_COLUMN_WRAP = ((uint32_t)XILA_GRAPHICS_FLEX_COLUMN | (uint32_t)XILA_GRAPHICS_FLEX_WRAP),
  XILA_GRAPHICS_FLEX_FLOW_COLUMN_REVERSE = ((uint32_t)XILA_GRAPHICS_FLEX_COLUMN | (uint32_t)XILA_GRAPHICS_FLEX_REVERSE),
  XILA_GRAPHICS_FLEX_FLOW_COLUMN_WRAP_REVERSE = (((uint32_t)XILA_GRAPHICS_FLEX_COLUMN | (uint32_t)XILA_GRAPHICS_FLEX_WRAP) | (uint32_t)XILA_GRAPHICS_FLEX_REVERSE),
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum XilaGraphicsFlexFlow XilaGraphicsFlexFlow;
#else
typedef uint32_t XilaGraphicsFlexFlow;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

enum XilaGraphicsAlign
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
  XILA_GRAPHICS_ALIGN_DEFAULT = 0,
  XILA_GRAPHICS_ALIGN_TOP_LEFT,
  XILA_GRAPHICS_ALIGN_TOP_MID,
  XILA_GRAPHICS_ALIGN_TOP_RIGHT,
  XILA_GRAPHICS_ALIGN_BOTTOM_LEFT,
  XILA_GRAPHICS_ALIGN_BOTTOM_MID,
  XILA_GRAPHICS_ALIGN_BOTTOM_RIGHT,
  XILA_GRAPHICS_ALIGN_LEFT_MID,
  XILA_GRAPHICS_ALIGN_RIGHT_MID,
  XILA_GRAPHICS_ALIGN_CENTER,
  XILA_GRAPHICS_ALIGN_OUT_TOP_LEFT,
  XILA_GRAPHICS_ALIGN_OUT_TOP_MID,
  XILA_GRAPHICS_ALIGN_OUT_TOP_RIGHT,
  XILA_GRAPHICS_ALIGN_OUT_BOTTOM_LEFT,
  XILA_GRAPHICS_ALIGN_OUT_BOTTOM_MID,
  XILA_GRAPHICS_ALIGN_OUT_BOTTOM_RIGHT,
  XILA_GRAPHICS_ALIGN_OUT_LEFT_TOP,
  XILA_GRAPHICS_ALIGN_OUT_LEFT_MID,
  XILA_GRAPHICS_ALIGN_OUT_LEFT_BOTTOM,
  XILA_GRAPHICS_ALIGN_OUT_RIGHT_TOP,
  XILA_GRAPHICS_ALIGN_OUT_RIGHT_MID,
  XILA_GRAPHICS_ALIGN_OUT_RIGHT_BOTTOM,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum XilaGraphicsAlign XilaGraphicsAlign;
#else
typedef uint32_t XilaGraphicsAlign;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

enum XilaGraphicsFlexAlign
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
  XILA_GRAPHICS_FLEX_ALIGN_START,
  XILA_GRAPHICS_FLEX_ALIGN_END,
  XILA_GRAPHICS_FLEX_ALIGN_CENTER,
  XILA_GRAPHICS_FLEX_ALIGN_SPACE_EVENLY,
  XILA_GRAPHICS_FLEX_ALIGN_SPACE_AROUND,
  XILA_GRAPHICS_FLEX_ALIGN_SPACE_BETWEEN,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum XilaGraphicsFlexAlign XilaGraphicsFlexAlign;
#else
typedef uint32_t XilaGraphicsFlexAlign;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

enum XilaGraphicsGridAlign
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
  XILA_GRAPHICS_GRID_ALIGN_START,
  XILA_GRAPHICS_GRID_ALIGN_CENTER,
  XILA_GRAPHICS_GRID_ALIGN_END,
  XILA_GRAPHICS_GRID_ALIGN_STRETCH,
  XILA_GRAPHICS_GRID_ALIGN_SPACE_EVENLY,
  XILA_GRAPHICS_GRID_ALIGN_SPACE_AROUND,
  XILA_GRAPHICS_GRID_ALIGN_SPACE_BETWEEN,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum XilaGraphicsGridAlign XilaGraphicsGridAlign;
#else
typedef uint32_t XilaGraphicsGridAlign;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

enum XilaGraphicsRollerMode
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
  XILA_GRAPHICS_ROLLER_MODE_NORMAL,
  XILA_GRAPHICS_ROLLER_MODE_INFINITE,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum XilaGraphicsRollerMode XilaGraphicsRollerMode;
#else
typedef uint32_t XilaGraphicsRollerMode;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

enum XilaGraphicsAnimEnable
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
  XILA_GRAPHICS_ANIM_ENABLE_OFF,
  XILA_GRAPHICS_ANIM_ENABLE_ON,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum XilaGraphicsAnimEnable XilaGraphicsAnimEnable;
#else
typedef uint32_t XilaGraphicsAnimEnable;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

/**
 * Mirrors LVGL's `lv_chart_type_t`; the host forwards the value unchanged.
 */
enum XilaGraphicsChartType
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
  XILA_GRAPHICS_CHART_TYPE_NONE,
  XILA_GRAPHICS_CHART_TYPE_LINE,
  XILA_GRAPHICS_CHART_TYPE_CURVE,
  XILA_GRAPHICS_CHART_TYPE_BAR,
  XILA_GRAPHICS_CHART_TYPE_STACKED,
  XILA_GRAPHICS_CHART_TYPE_SCATTER,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum XilaGraphicsChartType XilaGraphicsChartType;
#else
typedef uint32_t XilaGraphicsChartType;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

enum XilaGraphicsChartAxis
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
  XILA_GRAPHICS_CHART_AXIS_PRIMARY_Y = 0,
  XILA_GRAPHICS_CHART_AXIS_SECONDARY_Y = 1,
  XILA_GRAPHICS_CHART_AXIS_PRIMARY_X = 2,
  XILA_GRAPHICS_CHART_AXIS_SECONDARY_X = 4,
  XILA_GRAPHICS_CHART_AXIS_LAST,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum XilaGraphicsChartAxis XilaGraphicsChartAxis;
#else
typedef uint32_t XilaGraphicsChartAxis;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

enum XilaGraphicsFunctionCall
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
  XILA_GRAPHICS_FUNCTION_CALL_ABI_INFORMATION = 61490,
  XILA_GRAPHICS_FUNCTION_CALL_WINDOW_CREATE = 1037,
  XILA_GRAPHICS_FUNCTION_CALL_FILE_PICKER_CREATE = 61485,
  XILA_GRAPHICS_FUNCTION_CALL_FILE_PICKER_RESET = 61488,
  XILA_GRAPHICS_FUNCTION_CALL_FILE_PICKER_GET_STATUS = 61486,
  XILA_GRAPHICS_FUNCTION_CALL_FILE_PICKER_GET_PATH = 61487,
  XILA_GRAPHICS_FUNCTION_CALL_WINDOW_SET_ICON = 1042,
  XILA_GRAPHICS_FUNCTION_CALL_WINDOW_POP_EVENT = 61491,
  XILA_GRAPHICS_FUNCTION_CALL_WINDOW_WAIT_EVENT = 61492,
  XILA_GRAPHICS_FUNCTION_CALL_PERCENTAGE = 1034,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_CREATE = 248,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_DELETE = 1033,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_FLEX_FLOW = 554,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_FLEX_GROW = 555,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_HEIGHT = 564,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_WIDTH = 736,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_SIZE = 591,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_POS = 572,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_GET_X = 443,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_GET_Y = 446,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_GET_WIDTH = 442,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_GET_HEIGHT = 266,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_ALIGN = 236,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_UPDATE_LAYOUT = 753,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_FLEX_ALIGN = 553,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_LAYOUT = 568,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_GRID_DSC_ARRAY = 563,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_GRID_ALIGN = 561,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_GRID_CELL = 562,
  XILA_GRAPHICS_FUNCTION_CALL_GRID_FR = 61446,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_ADD_STATE = 234,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_GET_STATE = 288,
  XILA_GRAPHICS_FUNCTION_CALL_BUTTON_CREATE = 28,
  XILA_GRAPHICS_FUNCTION_CALL_CHECKBOX_CREATE = 100,
  XILA_GRAPHICS_FUNCTION_CALL_CHECKBOX_SET_TEXT = 102,
  XILA_GRAPHICS_FUNCTION_CALL_TABVIEW_CREATE = 980,
  XILA_GRAPHICS_FUNCTION_CALL_TABVIEW_ADD_TAB = 979,
  XILA_GRAPHICS_FUNCTION_CALL_TABVIEW_GET_TAB_ACTIVE = 982,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_ADD_FLAG = 232,
  XILA_GRAPHICS_FUNCTION_CALL_LABEL_CREATE = 160,
  XILA_GRAPHICS_FUNCTION_CALL_LABEL_SET_TEXT = 175,
  XILA_GRAPHICS_FUNCTION_CALL_BUTTONMATRIX_CREATE = 31,
  XILA_GRAPHICS_FUNCTION_CALL_BUTTONMATRIX_SET_MAP = 40,
  XILA_GRAPHICS_FUNCTION_CALL_BUTTONMATRIX_GET_SELECTED_BUTTON = 34,
  XILA_GRAPHICS_FUNCTION_CALL_ARC_CREATE = 1,
  XILA_GRAPHICS_FUNCTION_CALL_SLIDER_CREATE = 776,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_REMOVE_STATE = 520,
  XILA_GRAPHICS_FUNCTION_CALL_DROPDOWN_CREATE = 139,
  XILA_GRAPHICS_FUNCTION_CALL_DROPDOWN_SET_OPTIONS = 153,
  XILA_GRAPHICS_FUNCTION_CALL_DROPDOWN_SET_SELECTED = 155,
  XILA_GRAPHICS_FUNCTION_CALL_DROPDOWN_GET_SELECTED = 145,
  XILA_GRAPHICS_FUNCTION_CALL_DROPDOWN_GET_OPTION_COUNT = 142,
  XILA_GRAPHICS_FUNCTION_CALL_DROPDOWN_SET_SELECTED_HIGHLIGHT = 156,
  XILA_GRAPHICS_FUNCTION_CALL_DROPDOWN_OPEN = 151,
  XILA_GRAPHICS_FUNCTION_CALL_DROPDOWN_CLOSE = 138,
  XILA_GRAPHICS_FUNCTION_CALL_ROLLER_CREATE = 763,
  XILA_GRAPHICS_FUNCTION_CALL_ROLLER_SET_OPTIONS = 769,
  XILA_GRAPHICS_FUNCTION_CALL_ROLLER_SET_SELECTED = 770,
  XILA_GRAPHICS_FUNCTION_CALL_ROLLER_GET_SELECTED = 767,
  XILA_GRAPHICS_FUNCTION_CALL_ROLLER_GET_OPTION_COUNT = 764,
  XILA_GRAPHICS_FUNCTION_CALL_ROLLER_SET_VISIBLE_ROW_COUNT = 772,
  XILA_GRAPHICS_FUNCTION_CALL_CALENDAR_CREATE = 45,
  XILA_GRAPHICS_FUNCTION_CALL_CALENDAR_SET_MONTH_SHOWN = 55,
  XILA_GRAPHICS_FUNCTION_CALL_SPINBOX_CREATE = 792,
  XILA_GRAPHICS_FUNCTION_CALL_SPINBOX_SET_RANGE = 810,
  XILA_GRAPHICS_FUNCTION_CALL_SPINBOX_SET_VALUE = 813,
  XILA_GRAPHICS_FUNCTION_CALL_SPINBOX_GET_VALUE = 801,
  XILA_GRAPHICS_FUNCTION_CALL_SPINBOX_SET_STEP = 812,
  XILA_GRAPHICS_FUNCTION_CALL_SPINBOX_SET_DIGIT_FORMAT = 806,
  XILA_GRAPHICS_FUNCTION_CALL_SPINBOX_SET_ROLLOVER = 811,
  XILA_GRAPHICS_FUNCTION_CALL_SPINBOX_INCREMENT = 802,
  XILA_GRAPHICS_FUNCTION_CALL_SPINBOX_DECREMENT = 793,
  XILA_GRAPHICS_FUNCTION_CALL_CHART_CREATE = 63,
  XILA_GRAPHICS_FUNCTION_CALL_CHART_SET_TYPE = 96,
  XILA_GRAPHICS_FUNCTION_CALL_CHART_SET_POINT_COUNT = 88,
  XILA_GRAPHICS_FUNCTION_CALL_CHART_SET_AXIS_RANGE = 83,
  XILA_GRAPHICS_FUNCTION_CALL_LINE_CREATE = 188,
  XILA_GRAPHICS_FUNCTION_CALL_LINE_SET_POINTS = 194,
  XILA_GRAPHICS_FUNCTION_CALL_LINE_SET_Y_INVERT = 196,
  XILA_GRAPHICS_FUNCTION_CALL_TILEVIEW_CREATE = 1029,
  XILA_GRAPHICS_FUNCTION_CALL_TILEVIEW_ADD_TILE = 1028,
  XILA_GRAPHICS_FUNCTION_CALL_TILEVIEW_SET_TILE = 1031,
  XILA_GRAPHICS_FUNCTION_CALL_TILEVIEW_GET_TILE_ACTIVE = 1030,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_PADDING = 61445,
  XILA_GRAPHICS_FUNCTION_CALL_INDEXED_CANVAS_CREATE = 61440,
  XILA_GRAPHICS_FUNCTION_CALL_INDEXED_CANVAS_SET_PIXELS = 61441,
  XILA_GRAPHICS_FUNCTION_CALL_TEXTAREA_CREATE = 994,
  XILA_GRAPHICS_FUNCTION_CALL_TEXTAREA_SET_ONE_LINE = 1020,
  XILA_GRAPHICS_FUNCTION_CALL_TEXTAREA_SET_TEXT = 1025,
  XILA_GRAPHICS_FUNCTION_CALL_TEXTAREA_SET_MAX_LENGTH = 1019,
  XILA_GRAPHICS_FUNCTION_CALL_TEXTAREA_GET_TEXT = 1035,
  XILA_GRAPHICS_FUNCTION_CALL_TEXTAREA_GET_PASSWORD_MODE = 1009,
  XILA_GRAPHICS_FUNCTION_CALL_TEXTAREA_SET_PASSWORD_MODE = 1022,
  XILA_GRAPHICS_FUNCTION_CALL_TEXTAREA_SET_PASSWORD_SHOW_TIME = 1023,
  XILA_GRAPHICS_FUNCTION_CALL_TEXTAREA_SET_PASSWORD_BULLET = 1021,
  XILA_GRAPHICS_FUNCTION_CALL_KEYBOARD_CREATE = 61443,
  XILA_GRAPHICS_FUNCTION_CALL_KEYBOARD_SET_TEXTAREA = 61444,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_REMOVE_FLAG = 518,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_BACKGROUND = 61447,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_TEXT_COLOR = 61448,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_BORDER = 61449,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_RADIUS = 61450,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_TEXT_ALIGN = 61451,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_FONT = 61452,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_SURFACE = 61453,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_MIN_MAX_SIZE = 61454,
  XILA_GRAPHICS_FUNCTION_CALL_BAR_CREATE = 61455,
  XILA_GRAPHICS_FUNCTION_CALL_SWITCH_CREATE = 61456,
  XILA_GRAPHICS_FUNCTION_CALL_SPINNER_CREATE = 61457,
  XILA_GRAPHICS_FUNCTION_CALL_LED_CREATE = 180,
  XILA_GRAPHICS_FUNCTION_CALL_LED_SET_BRIGHTNESS = 185,
  XILA_GRAPHICS_FUNCTION_CALL_LED_ON = 184,
  XILA_GRAPHICS_FUNCTION_CALL_LED_OFF = 183,
  XILA_GRAPHICS_FUNCTION_CALL_LED_TOGGLE = 187,
  XILA_GRAPHICS_FUNCTION_CALL_RANGE_SET_RANGE = 61458,
  XILA_GRAPHICS_FUNCTION_CALL_RANGE_SET_VALUE = 61459,
  XILA_GRAPHICS_FUNCTION_CALL_RANGE_GET_VALUE = 61460,
  XILA_GRAPHICS_FUNCTION_CALL_RANGE_GET_START_VALUE = 61461,
  XILA_GRAPHICS_FUNCTION_CALL_RANGE_SET_MODE = 61462,
  XILA_GRAPHICS_FUNCTION_CALL_RANGE_SET_ORIENTATION = 61463,
  XILA_GRAPHICS_FUNCTION_CALL_SPINNER_SET_ANIMATION = 61464,
  XILA_GRAPHICS_FUNCTION_CALL_SPINNER_GET_ANIMATION_DURATION = 61465,
  XILA_GRAPHICS_FUNCTION_CALL_SPINNER_GET_ARC_SWEEP = 61466,
  XILA_GRAPHICS_FUNCTION_CALL_DROPDOWN_GET_SELECTED_STRING = 61467,
  XILA_GRAPHICS_FUNCTION_CALL_ROLLER_GET_SELECTED_STRING = 61468,
  XILA_GRAPHICS_FUNCTION_CALL_DROPDOWN_GET_HIGHLIGHT = 61469,
  XILA_GRAPHICS_FUNCTION_CALL_DROPDOWN_IS_OPEN_STATE = 61470,
  XILA_GRAPHICS_FUNCTION_CALL_CALENDAR_SET_TODAY = 61471,
  XILA_GRAPHICS_FUNCTION_CALL_CALENDAR_SET_HIGHLIGHTS = 61472,
  XILA_GRAPHICS_FUNCTION_CALL_CALENDAR_GET_SHOWN_DATE = 61473,
  XILA_GRAPHICS_FUNCTION_CALL_CHART_ADD_SERIES_SLOT = 61474,
  XILA_GRAPHICS_FUNCTION_CALL_CHART_SET_VALUES = 61475,
  XILA_GRAPHICS_FUNCTION_CALL_CHART_GET_VALUE = 61476,
  XILA_GRAPHICS_FUNCTION_CALL_LIST_ADD_TEXT_BUTTON = 61479,
  XILA_GRAPHICS_FUNCTION_CALL_LIST_CREATE = 61477,
  XILA_GRAPHICS_FUNCTION_CALL_LIST_ADD_TEXT = 61478,
  XILA_GRAPHICS_FUNCTION_CALL_LIST_SET_BUTTON_TEXT = 61480,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_THEME_VARIANT = 61481,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_THEME_ERROR = 61482,
  XILA_GRAPHICS_FUNCTION_CALL_BADGE_CREATE = 61483,
  XILA_GRAPHICS_FUNCTION_CALL_CARD_CREATE = 61484,
  XILA_GRAPHICS_FUNCTION_CALL_WINDOW_SET_CAPTION = 61489,
  XILA_GRAPHICS_FUNCTION_CALL_OBJECT_SET_TEXT_ROLE = 61493,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum XilaGraphicsFunctionCall XilaGraphicsFunctionCall;
#else
typedef uint32_t XilaGraphicsFunctionCall;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

enum XilaGraphicsEventCode
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
  XILA_GRAPHICS_EVENT_CODE_ALL = 0,
  XILA_GRAPHICS_EVENT_CODE_PRESSED = 1,
  XILA_GRAPHICS_EVENT_CODE_PRESSING = 2,
  XILA_GRAPHICS_EVENT_CODE_PRESS_LOST = 3,
  XILA_GRAPHICS_EVENT_CODE_SHORT_CLICKED = 4,
  XILA_GRAPHICS_EVENT_CODE_SINGLE_CLICKED = 5,
  XILA_GRAPHICS_EVENT_CODE_DOUBLE_CLICKED = 6,
  XILA_GRAPHICS_EVENT_CODE_TRIPLE_CLICKED = 7,
  XILA_GRAPHICS_EVENT_CODE_LONG_PRESSED = 8,
  XILA_GRAPHICS_EVENT_CODE_LONG_PRESSED_REPEAT = 9,
  XILA_GRAPHICS_EVENT_CODE_CLICKED = 10,
  XILA_GRAPHICS_EVENT_CODE_RELEASED = 11,
  XILA_GRAPHICS_EVENT_CODE_SCROLL_BEGIN = 12,
  XILA_GRAPHICS_EVENT_CODE_SCROLL_THROW_BEGIN = 13,
  XILA_GRAPHICS_EVENT_CODE_SCROLL_END = 14,
  XILA_GRAPHICS_EVENT_CODE_SCROLL = 15,
  XILA_GRAPHICS_EVENT_CODE_GESTURE = 16,
  XILA_GRAPHICS_EVENT_CODE_GESTURE_UP = 17,
  XILA_GRAPHICS_EVENT_CODE_GESTURE_DOWN = 18,
  XILA_GRAPHICS_EVENT_CODE_GESTURE_LEFT = 19,
  XILA_GRAPHICS_EVENT_CODE_GESTURE_RIGHT = 20,
  XILA_GRAPHICS_EVENT_CODE_KEY = 21,
  XILA_GRAPHICS_EVENT_CODE_ROTARY = 22,
  XILA_GRAPHICS_EVENT_CODE_FOCUSED = 23,
  XILA_GRAPHICS_EVENT_CODE_DEFOCUSED = 24,
  XILA_GRAPHICS_EVENT_CODE_LEAVE = 25,
  XILA_GRAPHICS_EVENT_CODE_HIT_TEST = 26,
  XILA_GRAPHICS_EVENT_CODE_INDEV_RESET = 27,
  XILA_GRAPHICS_EVENT_CODE_HOVER_OVER = 28,
  XILA_GRAPHICS_EVENT_CODE_HOVER_LEAVE = 29,
  XILA_GRAPHICS_EVENT_CODE_COVER_CHECK = 30,
  XILA_GRAPHICS_EVENT_CODE_REFRESH_EXT_DRAW_SIZE = 31,
  XILA_GRAPHICS_EVENT_CODE_DRAW_MAIN_BEGIN = 32,
  XILA_GRAPHICS_EVENT_CODE_DRAW_MAIN = 33,
  XILA_GRAPHICS_EVENT_CODE_DRAW_MAIN_END = 34,
  XILA_GRAPHICS_EVENT_CODE_DRAW_POST_BEGIN = 35,
  XILA_GRAPHICS_EVENT_CODE_DRAW_POST = 36,
  XILA_GRAPHICS_EVENT_CODE_DRAW_POST_END = 37,
  XILA_GRAPHICS_EVENT_CODE_DRAW_TASK_ADDED = 38,
  XILA_GRAPHICS_EVENT_CODE_VALUE_CHANGED = 39,
  XILA_GRAPHICS_EVENT_CODE_INSERT = 40,
  XILA_GRAPHICS_EVENT_CODE_REFRESH = 41,
  XILA_GRAPHICS_EVENT_CODE_READY = 42,
  XILA_GRAPHICS_EVENT_CODE_CANCEL = 43,
  XILA_GRAPHICS_EVENT_CODE_STATE_CHANGED = 44,
  XILA_GRAPHICS_EVENT_CODE_CHECKED = 45,
  XILA_GRAPHICS_EVENT_CODE_UNCHECKED = 46,
  XILA_GRAPHICS_EVENT_CODE_CREATE = 47,
  XILA_GRAPHICS_EVENT_CODE_DELETE = 48,
  XILA_GRAPHICS_EVENT_CODE_CHILD_CHANGED = 49,
  XILA_GRAPHICS_EVENT_CODE_CHILD_CREATED = 50,
  XILA_GRAPHICS_EVENT_CODE_CHILD_DELETED = 51,
  XILA_GRAPHICS_EVENT_CODE_SCREEN_UNLOAD_START = 52,
  XILA_GRAPHICS_EVENT_CODE_SCREEN_LOAD_START = 53,
  XILA_GRAPHICS_EVENT_CODE_SCREEN_LOADED = 54,
  XILA_GRAPHICS_EVENT_CODE_SCREEN_UNLOADED = 55,
  XILA_GRAPHICS_EVENT_CODE_SIZE_CHANGED = 56,
  XILA_GRAPHICS_EVENT_CODE_STYLE_CHANGED = 57,
  XILA_GRAPHICS_EVENT_CODE_LAYOUT_CHANGED = 58,
  XILA_GRAPHICS_EVENT_CODE_GET_SELF_SIZE = 59,
  XILA_GRAPHICS_EVENT_CODE_INVALIDATE_AREA = 60,
  XILA_GRAPHICS_EVENT_CODE_RESOLUTION_CHANGED = 61,
  XILA_GRAPHICS_EVENT_CODE_COLOR_FORMAT_CHANGED = 62,
  XILA_GRAPHICS_EVENT_CODE_REFRESH_REQUEST = 63,
  XILA_GRAPHICS_EVENT_CODE_REFRESH_START = 64,
  XILA_GRAPHICS_EVENT_CODE_REFRESH_READY = 65,
  XILA_GRAPHICS_EVENT_CODE_RENDER_START = 66,
  XILA_GRAPHICS_EVENT_CODE_RENDER_READY = 67,
  XILA_GRAPHICS_EVENT_CODE_FLUSH_START = 68,
  XILA_GRAPHICS_EVENT_CODE_FLUSH_FINISH = 69,
  XILA_GRAPHICS_EVENT_CODE_FLUSH_WAIT_START = 70,
  XILA_GRAPHICS_EVENT_CODE_FLUSH_WAIT_FINISH = 71,
  XILA_GRAPHICS_EVENT_CODE_SYNC_START = 72,
  XILA_GRAPHICS_EVENT_CODE_SYNC_FINISH = 73,
  XILA_GRAPHICS_EVENT_CODE_SYNC_WAIT_START = 74,
  XILA_GRAPHICS_EVENT_CODE_SYNC_WAIT_FINISH = 75,
  XILA_GRAPHICS_EVENT_CODE_UPDATE_LAYOUT_COMPLETED = 76,
  XILA_GRAPHICS_EVENT_CODE_VSYNC = 77,
  XILA_GRAPHICS_EVENT_CODE_VSYNC_REQUEST = 78,
  XILA_GRAPHICS_EVENT_CODE_LAST = 79,
  XILA_GRAPHICS_EVENT_CODE_LAST_CUSTOM = 32767,
  XILA_GRAPHICS_EVENT_CODE_PREPROCESS = 32768,
  XILA_GRAPHICS_EVENT_CODE_MARKED_DELETING = 65536,
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum XilaGraphicsEventCode XilaGraphicsEventCode;
#else
typedef uint32_t XilaGraphicsEventCode;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

enum XilaGraphicsObjectFlag
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
  XILA_GRAPHICS_OBJECT_FLAG_HIDDEN = (1 << 0),
  XILA_GRAPHICS_OBJECT_FLAG_CLICKABLE = (1 << 1),
  XILA_GRAPHICS_OBJECT_FLAG_CLICK_FOCUSABLE = (1 << 2),
  XILA_GRAPHICS_OBJECT_FLAG_CHECKABLE = (1 << 3),
  XILA_GRAPHICS_OBJECT_FLAG_SCROLLABLE = (1 << 4),
  XILA_GRAPHICS_OBJECT_FLAG_SCROLL_ELASTIC = (1 << 5),
  XILA_GRAPHICS_OBJECT_FLAG_SCROLL_MOMENTUM = (1 << 6),
  XILA_GRAPHICS_OBJECT_FLAG_SCROLL_ONE = (1 << 7),
  XILA_GRAPHICS_OBJECT_FLAG_SCROLL_CHAIN_HOR = (1 << 8),
  XILA_GRAPHICS_OBJECT_FLAG_SCROLL_CHAIN_VER = (1 << 9),
  XILA_GRAPHICS_OBJECT_FLAG_SCROLL_CHAIN = ((1 << 8) | (1 << 9)),
  XILA_GRAPHICS_OBJECT_FLAG_SCROLL_ON_FOCUS = (1 << 10),
  XILA_GRAPHICS_OBJECT_FLAG_SCROLL_WITH_ARROW = (1 << 11),
  XILA_GRAPHICS_OBJECT_FLAG_SNAPPABLE = (1 << 12),
  XILA_GRAPHICS_OBJECT_FLAG_PRESS_LOCK = (1 << 13),
  XILA_GRAPHICS_OBJECT_FLAG_EVENT_BUBBLE = (1 << 14),
  XILA_GRAPHICS_OBJECT_FLAG_GESTURE_BUBBLE = (1 << 15),
  XILA_GRAPHICS_OBJECT_FLAG_ADV_HITTEST = (1 << 16),
  XILA_GRAPHICS_OBJECT_FLAG_IGNORE_LAYOUT = (1 << 17),
  XILA_GRAPHICS_OBJECT_FLAG_FLOATING = (1 << 18),
  XILA_GRAPHICS_OBJECT_FLAG_SEND_DRAW_TASK_EVENTS = (1 << 19),
  XILA_GRAPHICS_OBJECT_FLAG_OVERFLOW_VISIBLE = (1 << 20),
  XILA_GRAPHICS_OBJECT_FLAG_EVENT_TRICKLE = (1 << 21),
  XILA_GRAPHICS_OBJECT_FLAG_STATE_TRICKLE = (1 << 22),
  XILA_GRAPHICS_OBJECT_FLAG_FLEX_IN_NEW_TRACK = (1 << 23),
  XILA_GRAPHICS_OBJECT_FLAG_LAYOUT2 = (1 << 24),
  XILA_GRAPHICS_OBJECT_FLAG_WIDGET1 = (1 << 25),
  XILA_GRAPHICS_OBJECT_FLAG_WIDGET2 = (1 << 26),
  XILA_GRAPHICS_OBJECT_FLAG_USER1 = (1 << 27),
  XILA_GRAPHICS_OBJECT_FLAG_USER2 = (1 << 28),
  XILA_GRAPHICS_OBJECT_FLAG_USER3 = (1 << 29),
  XILA_GRAPHICS_OBJECT_FLAG_USER4 = (1 << 30),
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum XilaGraphicsObjectFlag XilaGraphicsObjectFlag;
#else
typedef uint32_t XilaGraphicsObjectFlag;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

enum XilaGraphicsDir
#if defined(__cplusplus) || __STDC_VERSION__ >= 202311L
  : uint32_t
#endif // defined(__cplusplus) || __STDC_VERSION__ >= 202311L
 {
  XILA_GRAPHICS_DIR_NONE = 0,
  XILA_GRAPHICS_DIR_LEFT = (1 << 0),
  XILA_GRAPHICS_DIR_RIGHT = (1 << 1),
  XILA_GRAPHICS_DIR_TOP = (1 << 2),
  XILA_GRAPHICS_DIR_BOTTOM = (1 << 3),
  XILA_GRAPHICS_DIR_HOR = ((1 << 0) | (1 << 1)),
  XILA_GRAPHICS_DIR_VER = ((1 << 2) | (1 << 3)),
  XILA_GRAPHICS_DIR_ALL = ((((1 << 0) | (1 << 1)) | (1 << 2)) | (1 << 3)),
};
#ifndef __cplusplus
#if __STDC_VERSION__ >= 202311L
typedef enum XilaGraphicsDir XilaGraphicsDir;
#else
typedef uint32_t XilaGraphicsDir;
#endif // __STDC_VERSION__ >= 202311L
#endif // __cplusplus

typedef uint32_t XilaGraphicsObjectHandle;

typedef struct XilaGraphicsColor {
  uint8_t blue;
  uint8_t green;
  uint8_t red;
} XilaGraphicsColor;

typedef uint32_t XilaGraphicsState;

typedef int32_t XilaGraphicsValuePrecise;

typedef struct XilaGraphicsPointPrecise {
  XilaGraphicsValuePrecise x;
  XilaGraphicsValuePrecise y;
} XilaGraphicsPointPrecise;

/**
 * Build features and version of the graphics interface. A later version appends
 * fields, so `size` can be larger than this structure.
 */
typedef struct XilaGraphicsAbiInformation {
  uint32_t size;
  uint16_t major;
  uint16_t minor;
  uint64_t features;
} XilaGraphicsAbiInformation;

/**
 * Event record version 1. A clear presence flag means its fields are zero.
 */
typedef struct XilaGraphicsEventRecord {
  uint16_t size;
  uint8_t version;
  uint8_t flags;
  uint32_t kind;
  uint32_t target;
  uint32_t key;
  int32_t x;
  int32_t y;
  int32_t width;
  int32_t height;
} XilaGraphicsEventRecord;

#define XILA_GRAPHICS_STATE_DEFAULT 0

#define XILA_GRAPHICS_STATE_ALT 1

#define XILA_GRAPHICS_STATE_CHECKED 4

#define XILA_GRAPHICS_STATE_FOCUSED 8

#define XILA_GRAPHICS_STATE_FOCUS_KEY 16

#define XILA_GRAPHICS_STATE_EDITED 32

#define XILA_GRAPHICS_STATE_HOVERED 64

#define XILA_GRAPHICS_STATE_PRESSED 128

#define XILA_GRAPHICS_STATE_SCROLLED 256

#define XILA_GRAPHICS_STATE_DISABLED 512

#define XILA_GRAPHICS_STATE_USER_1 4096

#define XILA_GRAPHICS_STATE_USER_2 8192

#define XILA_GRAPHICS_STATE_USER_3 16384

#define XILA_GRAPHICS_STATE_USER_4 32768

#define XILA_GRAPHICS_STATE_ANY 65535

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

int32_t xila_graphics_abi_information(uint8_t *buffer, uint32_t capacity, uint32_t *required);

int32_t xila_graphics_window_create(XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_file_picker_create(XilaGraphicsObjectHandle parent,
                                         uint32_t mode,
                                         const char *initial,
                                         XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_file_picker_reset(XilaGraphicsObjectHandle picker,
                                        uint32_t mode,
                                        const char *initial);

int32_t xila_graphics_file_picker_get_status(XilaGraphicsObjectHandle picker,
                                             uint32_t *__result_pointer);

int32_t xila_graphics_file_picker_get_path(XilaGraphicsObjectHandle picker,
                                           char *buffer,
                                           uint32_t capacity,
                                           uint32_t *required);

int32_t xila_graphics_window_set_icon(XilaGraphicsObjectHandle window,
                                      const char *icon_string,
                                      struct XilaGraphicsColor icon_color);

int32_t xila_graphics_window_pop_event(XilaGraphicsObjectHandle window,
                                       uint32_t version,
                                       uint8_t *buffer,
                                       uint32_t capacity,
                                       uint32_t *required);

int32_t xila_graphics_window_wait_event(XilaGraphicsObjectHandle window, uint32_t timeout);

int32_t xila_graphics_percentage(int32_t value, int32_t *__result_pointer);

int32_t xila_graphics_object_create(XilaGraphicsObjectHandle parent,
                                    XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_object_delete(uint32_t object);

int32_t xila_graphics_object_set_flex_flow(XilaGraphicsObjectHandle obj, XilaGraphicsFlexFlow flow);

int32_t xila_graphics_object_set_flex_grow(XilaGraphicsObjectHandle obj, uint8_t grow);

int32_t xila_graphics_object_set_height(XilaGraphicsObjectHandle obj, int32_t h);

int32_t xila_graphics_object_set_width(XilaGraphicsObjectHandle obj, int32_t w);

int32_t xila_graphics_object_set_size(XilaGraphicsObjectHandle obj, int32_t w, int32_t h);

int32_t xila_graphics_object_set_pos(XilaGraphicsObjectHandle obj, int32_t x, int32_t y);

int32_t xila_graphics_object_get_x(XilaGraphicsObjectHandle obj, int32_t *__result_pointer);

int32_t xila_graphics_object_get_y(XilaGraphicsObjectHandle obj, int32_t *__result_pointer);

int32_t xila_graphics_object_get_width(XilaGraphicsObjectHandle obj, int32_t *__result_pointer);

int32_t xila_graphics_object_get_height(XilaGraphicsObjectHandle obj, int32_t *__result_pointer);

int32_t xila_graphics_object_align(XilaGraphicsObjectHandle obj,
                                   XilaGraphicsAlign align,
                                   int32_t x_ofs,
                                   int32_t y_ofs);

int32_t xila_graphics_object_update_layout(XilaGraphicsObjectHandle obj);

int32_t xila_graphics_object_set_flex_align(XilaGraphicsObjectHandle obj,
                                            XilaGraphicsFlexAlign main_place,
                                            XilaGraphicsFlexAlign cross_place,
                                            XilaGraphicsFlexAlign track_cross_place);

int32_t xila_graphics_object_set_layout(XilaGraphicsObjectHandle obj, uint32_t layout);

int32_t xila_graphics_object_set_grid_dsc_array(XilaGraphicsObjectHandle obj,
                                                const int32_t *col_dsc,
                                                const int32_t *row_dsc);

int32_t xila_graphics_object_set_grid_align(XilaGraphicsObjectHandle obj,
                                            XilaGraphicsGridAlign column_align,
                                            XilaGraphicsGridAlign row_align);

int32_t xila_graphics_object_set_grid_cell(XilaGraphicsObjectHandle obj,
                                           XilaGraphicsGridAlign column_align,
                                           int32_t col_pos,
                                           int32_t col_span,
                                           XilaGraphicsGridAlign row_align,
                                           int32_t row_pos,
                                           int32_t row_span);

int32_t xila_graphics_grid_fr(uint8_t weight, int32_t *__result_pointer);

int32_t xila_graphics_object_add_state(XilaGraphicsObjectHandle obj, XilaGraphicsState state);

int32_t xila_graphics_object_get_state(XilaGraphicsObjectHandle obj, uint32_t *__result_pointer);

int32_t xila_graphics_button_create(XilaGraphicsObjectHandle parent,
                                    XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_checkbox_create(XilaGraphicsObjectHandle parent,
                                      XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_checkbox_set_text(XilaGraphicsObjectHandle obj, const char *txt);

int32_t xila_graphics_tabview_create(XilaGraphicsObjectHandle parent,
                                     XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_tabview_add_tab(XilaGraphicsObjectHandle obj,
                                      const char *name,
                                      XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_tabview_get_tab_active(XilaGraphicsObjectHandle obj,
                                             uint32_t *__result_pointer);

int32_t xila_graphics_object_add_flag(XilaGraphicsObjectHandle obj, uint32_t f);

int32_t xila_graphics_label_create(XilaGraphicsObjectHandle parent,
                                   XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_label_set_text(XilaGraphicsObjectHandle obj, const char *text);

int32_t xila_graphics_buttonmatrix_create(XilaGraphicsObjectHandle parent,
                                          XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_buttonmatrix_set_map(XilaGraphicsObjectHandle obj, const char *const *map);

int32_t xila_graphics_buttonmatrix_get_selected_button(XilaGraphicsObjectHandle obj,
                                                       uint32_t *__result_pointer);

int32_t xila_graphics_arc_create(XilaGraphicsObjectHandle parent,
                                 XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_slider_create(XilaGraphicsObjectHandle parent,
                                    XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_object_remove_state(XilaGraphicsObjectHandle obj, XilaGraphicsState state);

int32_t xila_graphics_dropdown_create(XilaGraphicsObjectHandle parent,
                                      XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_dropdown_set_options(XilaGraphicsObjectHandle obj, const char *options);

int32_t xila_graphics_dropdown_set_selected(XilaGraphicsObjectHandle obj, uint32_t sel_opt);

int32_t xila_graphics_dropdown_get_selected(XilaGraphicsObjectHandle obj,
                                            uint32_t *__result_pointer);

int32_t xila_graphics_dropdown_get_option_count(XilaGraphicsObjectHandle obj,
                                                uint32_t *__result_pointer);

int32_t xila_graphics_dropdown_set_selected_highlight(XilaGraphicsObjectHandle obj, bool en);

int32_t xila_graphics_dropdown_open(XilaGraphicsObjectHandle dropdown_obj);

int32_t xila_graphics_dropdown_close(XilaGraphicsObjectHandle obj);

int32_t xila_graphics_roller_create(XilaGraphicsObjectHandle parent,
                                    XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_roller_set_options(XilaGraphicsObjectHandle obj,
                                         const char *options,
                                         XilaGraphicsRollerMode mode);

int32_t xila_graphics_roller_set_selected(XilaGraphicsObjectHandle obj,
                                          uint32_t sel_opt,
                                          XilaGraphicsAnimEnable anim);

int32_t xila_graphics_roller_get_selected(XilaGraphicsObjectHandle obj, uint32_t *__result_pointer);

int32_t xila_graphics_roller_get_option_count(XilaGraphicsObjectHandle obj,
                                              uint32_t *__result_pointer);

int32_t xila_graphics_roller_set_visible_row_count(XilaGraphicsObjectHandle obj, uint32_t row_cnt);

int32_t xila_graphics_calendar_create(XilaGraphicsObjectHandle parent,
                                      XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_calendar_set_month_shown(XilaGraphicsObjectHandle obj,
                                               uint32_t year,
                                               uint32_t month);

int32_t xila_graphics_spinbox_create(XilaGraphicsObjectHandle parent,
                                     XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_spinbox_set_range(XilaGraphicsObjectHandle obj,
                                        int32_t min_value,
                                        int32_t max_value);

int32_t xila_graphics_spinbox_set_value(XilaGraphicsObjectHandle obj, int32_t v);

int32_t xila_graphics_spinbox_get_value(XilaGraphicsObjectHandle obj, int32_t *__result_pointer);

int32_t xila_graphics_spinbox_set_step(XilaGraphicsObjectHandle obj, uint32_t step);

int32_t xila_graphics_spinbox_set_digit_format(XilaGraphicsObjectHandle obj,
                                               uint32_t digit_count,
                                               uint32_t sep_pos);

int32_t xila_graphics_spinbox_set_rollover(XilaGraphicsObjectHandle obj, bool rollover);

int32_t xila_graphics_spinbox_increment(XilaGraphicsObjectHandle obj);

int32_t xila_graphics_spinbox_decrement(XilaGraphicsObjectHandle obj);

int32_t xila_graphics_chart_create(XilaGraphicsObjectHandle parent,
                                   XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_chart_set_type(XilaGraphicsObjectHandle obj, XilaGraphicsChartType type_);

int32_t xila_graphics_chart_set_point_count(XilaGraphicsObjectHandle obj, uint32_t cnt);

int32_t xila_graphics_chart_set_axis_range(XilaGraphicsObjectHandle obj,
                                           XilaGraphicsChartAxis axis,
                                           int32_t min,
                                           int32_t max);

int32_t xila_graphics_line_create(XilaGraphicsObjectHandle parent,
                                  XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_line_set_points(XilaGraphicsObjectHandle obj,
                                      const struct XilaGraphicsPointPrecise *points,
                                      uint32_t point_num);

int32_t xila_graphics_line_set_y_invert(XilaGraphicsObjectHandle obj, bool en);

int32_t xila_graphics_tileview_create(XilaGraphicsObjectHandle parent,
                                      XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_tileview_add_tile(XilaGraphicsObjectHandle tv,
                                        uint8_t col_id,
                                        uint8_t row_id,
                                        uint32_t dir,
                                        XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_tileview_set_tile(XilaGraphicsObjectHandle obj,
                                        XilaGraphicsObjectHandle tile_obj,
                                        XilaGraphicsAnimEnable anim_en);

int32_t xila_graphics_tileview_get_tile_active(XilaGraphicsObjectHandle obj,
                                               XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_object_set_padding(XilaGraphicsObjectHandle object, int32_t padding);

int32_t xila_graphics_indexed_canvas_create(XilaGraphicsObjectHandle parent,
                                            uint16_t width,
                                            uint16_t height,
                                            XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_indexed_canvas_set_pixels(XilaGraphicsObjectHandle canvas,
                                                const uint8_t *pixels,
                                                uint32_t length,
                                                const uint32_t *palette,
                                                uint32_t colors);

int32_t xila_graphics_textarea_create(XilaGraphicsObjectHandle parent,
                                      XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_textarea_set_one_line(XilaGraphicsObjectHandle obj, bool en);

int32_t xila_graphics_textarea_set_text(XilaGraphicsObjectHandle obj, const char *txt);

int32_t xila_graphics_textarea_set_max_length(XilaGraphicsObjectHandle obj, uint32_t num);

int32_t xila_graphics_textarea_get_text(XilaGraphicsObjectHandle textarea,
                                        char *buffer,
                                        uint32_t capacity,
                                        uint32_t *required);

int32_t xila_graphics_textarea_get_password_mode(XilaGraphicsObjectHandle obj,
                                                 uint32_t *__result_pointer);

int32_t xila_graphics_textarea_set_password_mode(XilaGraphicsObjectHandle obj, bool en);

int32_t xila_graphics_textarea_set_password_show_time(XilaGraphicsObjectHandle obj, uint32_t time);

int32_t xila_graphics_textarea_set_password_bullet(XilaGraphicsObjectHandle obj,
                                                   const char *bullet);

int32_t xila_graphics_keyboard_create(XilaGraphicsObjectHandle parent,
                                      XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_keyboard_set_textarea(XilaGraphicsObjectHandle keyboard,
                                            XilaGraphicsObjectHandle textarea);

int32_t xila_graphics_object_remove_flag(XilaGraphicsObjectHandle obj, uint32_t f);

int32_t xila_graphics_object_set_background(XilaGraphicsObjectHandle object,
                                            uint32_t rgb,
                                            uint8_t opacity,
                                            uint32_t selector);

int32_t xila_graphics_object_set_text_color(XilaGraphicsObjectHandle object,
                                            uint32_t rgb,
                                            uint32_t selector);

int32_t xila_graphics_object_set_border(XilaGraphicsObjectHandle object,
                                        uint32_t rgb,
                                        int32_t width,
                                        uint32_t side,
                                        uint32_t selector);

int32_t xila_graphics_object_set_radius(XilaGraphicsObjectHandle object,
                                        int32_t radius,
                                        uint32_t selector);

int32_t xila_graphics_object_set_text_align(XilaGraphicsObjectHandle object,
                                            uint32_t align,
                                            uint32_t selector);

int32_t xila_graphics_object_set_font(XilaGraphicsObjectHandle object,
                                      uint32_t font,
                                      uint32_t selector);

int32_t xila_graphics_object_set_surface(XilaGraphicsObjectHandle object, uint32_t surface);

int32_t xila_graphics_object_set_min_max_size(XilaGraphicsObjectHandle object,
                                              int32_t min_width,
                                              int32_t max_width,
                                              int32_t min_height,
                                              int32_t max_height,
                                              uint32_t selector);

int32_t xila_graphics_bar_create(XilaGraphicsObjectHandle parent,
                                 XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_switch_create(XilaGraphicsObjectHandle parent,
                                    XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_spinner_create(XilaGraphicsObjectHandle parent,
                                     XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_led_create(XilaGraphicsObjectHandle parent,
                                 XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_led_set_brightness(XilaGraphicsObjectHandle obj, uint8_t bright);

int32_t xila_graphics_led_on(XilaGraphicsObjectHandle led);

int32_t xila_graphics_led_off(XilaGraphicsObjectHandle led);

int32_t xila_graphics_led_toggle(XilaGraphicsObjectHandle obj);

int32_t xila_graphics_range_set_range(XilaGraphicsObjectHandle object, int32_t min, int32_t max);

int32_t xila_graphics_range_set_value(XilaGraphicsObjectHandle object,
                                      int32_t value,
                                      bool animated);

int32_t xila_graphics_range_get_value(XilaGraphicsObjectHandle object, int32_t *__result_pointer);

int32_t xila_graphics_range_get_start_value(XilaGraphicsObjectHandle object,
                                            int32_t *__result_pointer);

int32_t xila_graphics_range_set_mode(XilaGraphicsObjectHandle object, uint32_t mode);

int32_t xila_graphics_range_set_orientation(XilaGraphicsObjectHandle object, uint32_t orientation);

int32_t xila_graphics_spinner_set_animation(XilaGraphicsObjectHandle object,
                                            uint32_t duration_ms,
                                            uint32_t sweep_degrees);

int32_t xila_graphics_spinner_get_animation_duration(XilaGraphicsObjectHandle object,
                                                     uint32_t *__result_pointer);

int32_t xila_graphics_spinner_get_arc_sweep(XilaGraphicsObjectHandle object,
                                            uint32_t *__result_pointer);

int32_t xila_graphics_dropdown_get_selected_string(XilaGraphicsObjectHandle object,
                                                   char *output,
                                                   uint32_t capacity,
                                                   uint32_t *required);

int32_t xila_graphics_roller_get_selected_string(XilaGraphicsObjectHandle object,
                                                 char *output,
                                                 uint32_t capacity,
                                                 uint32_t *required);

int32_t xila_graphics_dropdown_get_highlight(XilaGraphicsObjectHandle object,
                                             uint32_t *__result_pointer);

int32_t xila_graphics_dropdown_is_open_state(XilaGraphicsObjectHandle object,
                                             uint32_t *__result_pointer);

int32_t xila_graphics_calendar_set_today(XilaGraphicsObjectHandle calendar,
                                         uint32_t year,
                                         uint32_t month,
                                         uint32_t day);

int32_t xila_graphics_calendar_set_highlights(XilaGraphicsObjectHandle calendar,
                                              const uint8_t *dates,
                                              uint32_t count);

int32_t xila_graphics_calendar_get_shown_date(XilaGraphicsObjectHandle calendar, uint8_t *output);

int32_t xila_graphics_chart_add_series_slot(XilaGraphicsObjectHandle chart,
                                            uint32_t rgb,
                                            uint32_t *__result_pointer);

int32_t xila_graphics_chart_set_values(XilaGraphicsObjectHandle chart,
                                       uint32_t series_slot,
                                       const int32_t *values,
                                       uint32_t count);

int32_t xila_graphics_chart_get_value(XilaGraphicsObjectHandle chart,
                                      uint32_t series_slot,
                                      uint32_t index,
                                      int32_t *__result_pointer);

int32_t xila_graphics_list_add_text_button(XilaGraphicsObjectHandle list,
                                           const char *text,
                                           XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_list_create(XilaGraphicsObjectHandle parent,
                                  XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_list_add_text(XilaGraphicsObjectHandle list,
                                    const char *text,
                                    XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_list_set_button_text(XilaGraphicsObjectHandle list,
                                           XilaGraphicsObjectHandle button,
                                           const char *text);

int32_t xila_graphics_object_set_theme_variant(XilaGraphicsObjectHandle object, uint32_t variant);

int32_t xila_graphics_object_set_theme_error(XilaGraphicsObjectHandle object, bool error);

int32_t xila_graphics_badge_create(XilaGraphicsObjectHandle parent,
                                   const char *text,
                                   uint32_t variant,
                                   XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_card_create(XilaGraphicsObjectHandle parent,
                                  XilaGraphicsObjectHandle *__result_pointer);

int32_t xila_graphics_window_set_caption(XilaGraphicsObjectHandle window,
                                         const char *name,
                                         XilaGraphicsObjectHandle label);

int32_t xila_graphics_object_set_text_role(XilaGraphicsObjectHandle object, uint32_t role);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* XILA_GRAPHICS_H */
